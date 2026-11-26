//! Style, numbering and property resolution. Word layers properties as
//! document defaults < paragraph style chain < numbering level < direct
//! formatting (and character style < direct for runs); every layer here is a
//! set of `Option`s and `over` lets the later layer win field by field.

use std::collections::HashMap;

use super::model::{marks, Align, ListRef, NumDef, NumLevel, ParaLook, RunLook, StyleInfo};
use super::xml::El;

/// Twentieths of a point.
pub(crate) fn twips(value: &str) -> Option<f32> {
    value.trim().parse::<f32>().ok().map(|v| v / 20.0)
}

/// `#rrggbb` from a six-digit hex value; `auto` and anything else is `None`.
pub(crate) fn hex_color(value: &str) -> Option<String> {
    let value = value.trim();
    (value.len() == 6 && value.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("#{}", value.to_ascii_lowercase()))
}

fn on_off(el: &El) -> bool {
    !matches!(el.attr("val"), Some("false" | "0" | "off" | "none"))
}

/// The named highlight colours of `w:highlight`.
fn highlight_color(name: &str) -> Option<&'static str> {
    Some(match name {
        "yellow" => "#ffff00",
        "green" => "#00ff00",
        "cyan" => "#00ffff",
        "magenta" => "#ff00ff",
        "blue" => "#0000ff",
        "red" => "#ff0000",
        "darkBlue" => "#000080",
        "darkCyan" => "#008080",
        "darkGreen" => "#008000",
        "darkMagenta" => "#800080",
        "darkRed" => "#800000",
        "darkYellow" => "#808000",
        "darkGray" => "#808080",
        "lightGray" => "#c0c0c0",
        "black" => "#000000",
        "white" => "#ffffff",
        _ => return None,
    })
}

/// Keeps a font family name usable as a CSS family: no quotes, no
/// separators, bounded length.
fn font_name(name: &str) -> Option<String> {
    let clean: String = name
        .chars()
        .filter(|c| !matches!(c, '"' | '\'' | ';' | ',' | '{' | '}' | '\\' | '<' | '>'))
        .take(64)
        .collect();
    let clean = clean.trim();
    (!clean.is_empty()).then(|| clean.to_string())
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct RunProps {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    /// `Some(SUPERSCRIPT | SUBSCRIPT | 0)`.
    pub vert: Option<u16>,
    pub caps: Option<bool>,
    pub small_caps: Option<bool>,
    pub hidden: Option<bool>,
    pub size: Option<f32>,
    pub color: Option<Option<String>>,
    pub highlight: Option<Option<String>>,
    pub font: Option<String>,
    pub style: Option<String>,
}

macro_rules! over_fields {
    ($self:ident, $over:ident, $($field:ident),*) => {
        $(if $over.$field.is_some() { $self.$field = $over.$field.clone(); })*
    };
}

impl RunProps {
    pub fn parse(rpr: &El) -> Self {
        let mut props = RunProps::default();
        for el in rpr.children() {
            match &*el.name {
                "b" => props.bold = Some(on_off(el)),
                "i" => props.italic = Some(on_off(el)),
                "u" => props.underline = Some(el.attr("val") != Some("none")),
                "strike" | "dstrike" => props.strike = Some(on_off(el)),
                "caps" => props.caps = Some(on_off(el)),
                "smallCaps" => props.small_caps = Some(on_off(el)),
                "vanish" | "specVanish" | "webHidden" => props.hidden = Some(on_off(el)),
                "vertAlign" => {
                    props.vert = Some(match el.attr("val") {
                        Some("superscript") => marks::SUPERSCRIPT,
                        Some("subscript") => marks::SUBSCRIPT,
                        _ => 0,
                    })
                }
                "sz" => {
                    if let Some(half) = el.attr("val").and_then(|v| v.parse::<f32>().ok()) {
                        if half > 0.0 && half <= 3276.0 {
                            props.size = Some(half / 2.0);
                        }
                    }
                }
                "color" => props.color = Some(el.attr("val").and_then(hex_color)),
                "highlight" => {
                    props.highlight =
                        Some(el.attr("val").and_then(highlight_color).map(str::to_string))
                }
                "shd" => {
                    if props.highlight.is_none() {
                        if let Some(fill) = el.attr("fill").and_then(hex_color) {
                            props.highlight = Some(Some(fill));
                        }
                    }
                }
                "rFonts" => {
                    if let Some(font) = el.attr("ascii").or(el.attr("hAnsi")).and_then(font_name) {
                        props.font = Some(font);
                    }
                }
                "rStyle" => props.style = el.attr("val").map(str::to_string),
                _ => {}
            }
        }
        props
    }

    pub fn over(&mut self, over: &RunProps) {
        over_fields!(
            self, over, bold, italic, underline, strike, vert, caps, small_caps, hidden, size,
            color, highlight, font, style
        );
    }

    /// The fully resolved look of a style's runs.
    pub fn look(&self) -> RunLook {
        RunLook {
            marks: self.marks(),
            size: self.size,
            color: self.color.clone().flatten(),
            highlight: self.highlight.clone().flatten(),
            font: self.font.clone(),
        }
    }

    /// Toggle bits this layer sets on and off.
    pub fn toggles(&self) -> (u16, u16) {
        let mut on = 0;
        let mut off = 0;
        let mut set = |flag: Option<bool>, bit: u16| match flag {
            Some(true) => on |= bit,
            Some(false) => off |= bit,
            None => {}
        };
        set(self.bold, marks::BOLD);
        set(self.italic, marks::ITALIC);
        set(self.underline, marks::UNDERLINE);
        set(self.strike, marks::STRIKE);
        set(self.caps, marks::CAPS);
        set(self.small_caps, marks::SMALL_CAPS);
        match self.vert {
            Some(0) => off |= marks::SUPERSCRIPT | marks::SUBSCRIPT,
            Some(v) => on |= v,
            None => {}
        }
        (on, off)
    }

    pub fn marks(&self) -> u16 {
        let mut m = 0;
        let mut set = |flag: Option<bool>, bit: u16| {
            if flag == Some(true) {
                m |= bit;
            }
        };
        set(self.bold, marks::BOLD);
        set(self.italic, marks::ITALIC);
        set(self.underline, marks::UNDERLINE);
        set(self.strike, marks::STRIKE);
        set(self.caps, marks::CAPS);
        set(self.small_caps, marks::SMALL_CAPS);
        m | self.vert.unwrap_or(0)
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ParaProps {
    pub style: Option<String>,
    /// `(numId, ilvl)`; numId `0` removes inherited numbering.
    pub num: Option<(String, Option<u8>)>,
    pub align: Option<Option<Align>>,
    pub indent_left: Option<f32>,
    pub indent_right: Option<f32>,
    pub indent_first: Option<f32>,
    pub space_before: Option<f32>,
    pub space_after: Option<f32>,
    pub line_height: Option<Option<f32>>,
    pub outline: Option<u8>,
    pub page_break_before: Option<bool>,
    pub shade: Option<Option<String>>,
}

impl ParaProps {
    pub fn parse(ppr: &El) -> Self {
        let mut props = ParaProps::default();
        for el in ppr.children() {
            match &*el.name {
                "pStyle" => props.style = el.attr("val").map(str::to_string),
                "numPr" => {
                    let id = el.val("numId").map(str::to_string);
                    let level = el.val("ilvl").and_then(|v| v.parse::<u8>().ok());
                    if let Some(id) = id {
                        props.num = Some((id, level));
                    } else if let Some(level) = level {
                        // A level alone keeps the style's list, at this level.
                        props.num = Some((String::new(), Some(level)));
                    }
                }
                "jc" => {
                    props.align = Some(match el.attr("val") {
                        Some("left" | "start") => Some(Align::Left),
                        Some("center") => Some(Align::Center),
                        Some("right" | "end") => Some(Align::Right),
                        Some(
                            "both" | "distribute" | "lowKashida" | "mediumKashida" | "highKashida"
                            | "thaiDistribute",
                        ) => Some(Align::Justify),
                        _ => None,
                    })
                }
                "ind" => {
                    if let Some(v) = el.attr("left").or(el.attr("start")).and_then(twips) {
                        props.indent_left = Some(v);
                    }
                    if let Some(v) = el.attr("right").or(el.attr("end")).and_then(twips) {
                        props.indent_right = Some(v);
                    }
                    if let Some(v) = el.attr("hanging").and_then(twips) {
                        props.indent_first = Some(-v);
                    } else if let Some(v) = el.attr("firstLine").and_then(twips) {
                        props.indent_first = Some(v);
                    }
                }
                "spacing" => {
                    if el
                        .attr("beforeAutospacing")
                        .is_some_and(|v| v != "0" && v != "false")
                    {
                        props.space_before = Some(14.0);
                    } else if let Some(v) = el.attr("before").and_then(twips) {
                        props.space_before = Some(v);
                    }
                    if el
                        .attr("afterAutospacing")
                        .is_some_and(|v| v != "0" && v != "false")
                    {
                        props.space_after = Some(14.0);
                    } else if let Some(v) = el.attr("after").and_then(twips) {
                        props.space_after = Some(v);
                    }
                    if let Some(line) = el.attr("line").and_then(|v| v.parse::<f32>().ok()) {
                        let rule = el.attr("lineRule").unwrap_or("auto");
                        // Exact and at-least spacing depend on the font's
                        // metrics; only the proportional form maps cleanly.
                        props.line_height = Some(
                            (rule == "auto" && line > 0.0).then(|| (line / 240.0).clamp(0.5, 5.0)),
                        );
                    }
                }
                "outlineLvl" => props.outline = el.attr("val").and_then(|v| v.parse::<u8>().ok()),
                "pageBreakBefore" => props.page_break_before = Some(on_off(el)),
                "shd" => props.shade = Some(el.attr("fill").and_then(hex_color)),
                _ => {}
            }
        }
        props
    }

    /// The layout fields, clamped to sane ranges.
    pub fn look(&self) -> ParaLook {
        ParaLook {
            align: self.align.flatten(),
            indent_left: self.indent_left.map(|v| v.clamp(-720.0, 1440.0)),
            indent_right: self.indent_right.map(|v| v.clamp(-720.0, 1440.0)),
            indent_first: self.indent_first.map(|v| v.clamp(-720.0, 720.0)),
            space_before: self.space_before.map(|v| v.clamp(0.0, 400.0)),
            space_after: self.space_after.map(|v| v.clamp(0.0, 400.0)),
            line_height: self.line_height.flatten(),
            shade: self.shade.clone().flatten(),
            page_break_before: self.page_break_before,
        }
    }

    /// The list this layer names, `Some(None)` when it turns numbering off.
    pub fn list(&self) -> Option<Option<ListRef>> {
        let (id, level) = self.num.as_ref()?;
        if id.is_empty() {
            return None;
        }
        Some((id != "0").then(|| ListRef {
            id: id.clone(),
            level: level.unwrap_or(0).min(8),
        }))
    }

    pub fn over(&mut self, over: &ParaProps) {
        over_fields!(
            self,
            over,
            style,
            align,
            indent_left,
            indent_right,
            indent_first,
            space_before,
            space_after,
            line_height,
            outline,
            page_break_before,
            shade
        );
        if let Some((id, level)) = &over.num {
            if id.is_empty() {
                if let Some((_, own)) = &mut self.num {
                    *own = *level;
                }
            } else {
                self.num = Some((id.clone(), *level));
            }
        }
    }
}

#[derive(Debug, Default)]
struct Style {
    name: String,
    paragraph: bool,
    based_on: Option<String>,
    next: Option<String>,
    para: ParaProps,
    run: RunProps,
    /// Table styles: whether `tblBorders` draws any border.
    bordered: Option<bool>,
}

#[derive(Debug, Default)]
pub(crate) struct Styles {
    styles: HashMap<String, Style>,
    default_para: Option<String>,
    pub doc_run: RunProps,
    pub doc_para: ParaProps,
}

/// Any border in a `tblBorders` element that actually draws.
pub(crate) fn draws_border(borders: &El) -> bool {
    borders
        .children()
        .any(|b| !matches!(b.attr("val"), None | Some("none" | "nil")))
}

/// Resolved paragraph style.
#[derive(Debug, Default)]
pub(crate) struct ParaStyle {
    pub name: String,
    pub para: ParaProps,
    pub run: RunProps,
}

const MAX_CHAIN: usize = 32;

impl Styles {
    pub fn parse(els: &[El]) -> Self {
        let mut out = Styles::default();
        for el in els {
            match &*el.name {
                "docDefaults" => {
                    if let Some(rpr) = el.child("rPrDefault").and_then(|d| d.child("rPr")) {
                        out.doc_run = RunProps::parse(rpr);
                    }
                    if let Some(ppr) = el.child("pPrDefault").and_then(|d| d.child("pPr")) {
                        out.doc_para = ParaProps::parse(ppr);
                    }
                }
                "style" => {
                    let Some(id) = el.attr("styleId") else {
                        continue;
                    };
                    let kind = el.attr("type").unwrap_or("paragraph");
                    if kind == "paragraph"
                        && matches!(el.attr("default"), Some("1" | "true" | "on"))
                    {
                        out.default_para = Some(id.to_string());
                    }
                    let style = Style {
                        name: el.val("name").unwrap_or(id).to_string(),
                        paragraph: kind == "paragraph",
                        based_on: el.val("basedOn").map(str::to_string),
                        next: el.val("next").map(str::to_string),
                        para: el.child("pPr").map(ParaProps::parse).unwrap_or_default(),
                        run: el.child("rPr").map(RunProps::parse).unwrap_or_default(),
                        bordered: el
                            .child("tblPr")
                            .and_then(|t| t.child("tblBorders"))
                            .map(draws_border),
                    };
                    out.styles.insert(id.to_string(), style);
                }
                _ => {}
            }
        }
        out
    }

    /// The style chain from the root ancestor down to `id`.
    fn chain(&self, id: &str) -> Vec<&Style> {
        let mut chain = Vec::new();
        let mut next = Some(id);
        while let Some(id) = next {
            if chain.len() >= MAX_CHAIN {
                break;
            }
            let Some(style) = self.styles.get(id) else {
                break;
            };
            chain.push(style);
            next = style.based_on.as_deref();
        }
        chain.reverse();
        chain
    }

    pub fn para_style(&self, id: Option<&str>) -> ParaStyle {
        let id = id.or(self.default_para.as_deref());
        let mut resolved = ParaStyle {
            para: self.doc_para.clone(),
            run: self.doc_run.clone(),
            ..Default::default()
        };
        if let Some(id) = id {
            for style in self.chain(id) {
                resolved.para.over(&style.para);
                resolved.run.over(&style.run);
                resolved.name.clone_from(&style.name);
            }
        }
        resolved
    }

    /// The style of paragraphs that name none.
    pub fn default_id(&self) -> String {
        self.default_para.clone().unwrap_or_else(|| "Normal".into())
    }

    pub fn is_paragraph_style(&self, id: &str) -> bool {
        self.styles.get(id).is_some_and(|s| s.paragraph)
    }

    /// Paragraph styles offered in the editor's style menu when present.
    pub fn menu_ids(&self) -> Vec<String> {
        const NAMES: [&str; 12] = [
            "normal",
            "title",
            "subtitle",
            "heading 1",
            "heading 2",
            "heading 3",
            "heading 4",
            "heading 5",
            "heading 6",
            "quote",
            "intense quote",
            "list paragraph",
        ];
        let mut ids: Vec<(usize, &String)> = self
            .styles
            .iter()
            .filter(|(_, s)| s.paragraph)
            .filter_map(|(id, s)| {
                let name = s.name.to_ascii_lowercase();
                NAMES.iter().position(|n| *n == name).map(|rank| (rank, id))
            })
            .collect();
        ids.sort();
        ids.into_iter().map(|(_, id)| id.clone()).collect()
    }

    /// A paragraph style resolved for the frontend.
    pub fn info(&self, id: &str) -> StyleInfo {
        let resolved = self.para_style(Some(id));
        let own = self.styles.get(id);
        StyleInfo {
            id: id.to_string(),
            name: own
                .map(|s| s.name.clone())
                .unwrap_or_else(|| id.to_string()),
            heading: heading_level(&resolved.name, resolved.para.outline),
            next: own
                .and_then(|s| s.next.clone())
                .filter(|n| n != id && self.is_paragraph_style(n)),
            para: resolved.para.look(),
            run: resolved.run.look(),
            num: resolved.para.list().flatten(),
        }
    }

    pub fn char_style(&self, id: &str) -> RunProps {
        let mut run = RunProps::default();
        for style in self.chain(id) {
            run.over(&style.run);
        }
        run
    }

    pub fn table_bordered(&self, id: &str) -> Option<bool> {
        self.chain(id).iter().rev().find_map(|s| s.bordered)
    }
}

/// Heading level of a paragraph, by style name first, then outline level.
pub(crate) fn heading_level(style_name: &str, outline: Option<u8>) -> Option<u8> {
    let name = style_name.to_ascii_lowercase();
    if name == "title" {
        return Some(1);
    }
    if let Some(n) = name.strip_prefix("heading").map(str::trim) {
        if let Ok(n) = n.parse::<u8>() {
            if (1..=9).contains(&n) {
                return Some(n.min(6));
            }
        }
    }
    outline.filter(|&l| l < 9).map(|l| (l + 1).min(6))
}

#[derive(Debug, Default, Clone)]
struct Level {
    fmt: String,
    text: String,
    start: u32,
    para: ParaProps,
}

#[derive(Debug, Default)]
struct Num {
    abstract_id: String,
    starts: HashMap<u8, u32>,
}

/// Numbering definitions (`w:num` over `w:abstractNum`).
#[derive(Debug, Default)]
pub(crate) struct Numbering {
    abstracts: HashMap<String, HashMap<u8, Level>>,
    nums: HashMap<String, Num>,
}

/// At most this many list instances are sent to the frontend.
const MAX_NUMS: usize = 400;

impl Numbering {
    pub fn parse(els: &[El]) -> Self {
        let mut out = Numbering::default();
        for el in els {
            match &*el.name {
                "abstractNum" => {
                    let Some(id) = el.attr("abstractNumId") else {
                        continue;
                    };
                    let mut levels = HashMap::new();
                    for lvl in el.children().filter(|c| &*c.name == "lvl") {
                        let Some(ilvl) = lvl.attr("ilvl").and_then(|v| v.parse::<u8>().ok()) else {
                            continue;
                        };
                        if ilvl > 8 {
                            continue;
                        }
                        levels.insert(
                            ilvl,
                            Level {
                                fmt: lvl.val("numFmt").unwrap_or("decimal").to_string(),
                                text: lvl.val("lvlText").unwrap_or("").to_string(),
                                start: lvl.val("start").and_then(|v| v.parse().ok()).unwrap_or(1),
                                para: lvl.child("pPr").map(ParaProps::parse).unwrap_or_default(),
                            },
                        );
                    }
                    out.abstracts.insert(id.to_string(), levels);
                }
                "num" => {
                    let Some(id) = el.attr("numId") else { continue };
                    let Some(abstract_id) = el.val("abstractNumId") else {
                        continue;
                    };
                    let mut starts = HashMap::new();
                    for o in el.children().filter(|c| &*c.name == "lvlOverride") {
                        let level = o.attr("ilvl").and_then(|v| v.parse::<u8>().ok());
                        let start = o.val("startOverride").and_then(|v| v.parse::<u32>().ok());
                        if let (Some(level), Some(start)) = (level, start) {
                            starts.insert(level, start);
                        }
                    }
                    out.nums.insert(
                        id.to_string(),
                        Num {
                            abstract_id: abstract_id.to_string(),
                            starts,
                        },
                    );
                }
                _ => {}
            }
        }
        out
    }

    pub fn has(&self, num_id: &str) -> bool {
        self.nums
            .get(num_id)
            .is_some_and(|n| self.abstracts.contains_key(&n.abstract_id))
    }

    /// Every list instance with its levels, in `numId` order.
    pub fn defs(&self) -> Vec<NumDef> {
        let mut ids: Vec<&String> = self.nums.keys().filter(|id| self.has(id)).collect();
        ids.sort_by_key(|id| (id.parse::<u64>().unwrap_or(u64::MAX), (*id).clone()));
        ids.truncate(MAX_NUMS);
        ids.into_iter()
            .map(|id| {
                let num = &self.nums[id];
                let levels = &self.abstracts[&num.abstract_id];
                NumDef {
                    id: id.clone(),
                    levels: (0..9u8)
                        .map(|l| {
                            let def = levels.get(&l).cloned().unwrap_or_default();
                            let look = def.para.look();
                            NumLevel {
                                text: if def.fmt == "bullet" {
                                    bullet(&def.text)
                                } else {
                                    def.text.chars().take(32).collect()
                                },
                                format: if def.fmt.is_empty() {
                                    "decimal".into()
                                } else {
                                    def.fmt
                                },
                                start: num.starts.get(&l).copied().unwrap_or(
                                    if levels.contains_key(&l) {
                                        def.start
                                    } else {
                                        1
                                    },
                                ),
                                indent_left: look.indent_left,
                                indent_first: look.indent_first,
                            }
                        })
                        .collect(),
                }
            })
            .collect()
    }
}

/// Bullets are mostly Symbol or Wingdings code points; map the common ones
/// to their Unicode shapes and any other symbol-font glyph to a disc.
pub(crate) fn bullet(text: &str) -> String {
    let Some(c) = text.chars().next() else {
        return String::new();
    };
    match c {
        '\u{F0B7}' | '\u{B7}' | '\u{2022}' => "•".into(),
        'o' | '\u{F06F}' => "◦".into(),
        '\u{F0A7}' | '§' | '\u{F0A8}' => "▪".into(),
        '\u{F0D8}' => "➢".into(),
        '\u{F0FC}' => "✓".into(),
        '\u{F076}' => "❖".into(),
        '-' | '–' | '—' | '>' | '*' | '■' | '□' | '○' | '●' | '◆' | '►' | '✓' | '➢' => {
            c.to_string()
        }
        c if ('\u{F000}'..='\u{F0FF}').contains(&c) => "•".into(),
        c if c.is_control() => "•".into(),
        c => c.to_string(),
    }
}

fn roman(mut n: u32) -> String {
    if n == 0 || n >= 4000 {
        return n.to_string();
    }
    const TABLE: [(u32, &str); 13] = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut out = String::new();
    for (value, digits) in TABLE {
        while n >= value {
            out.push_str(digits);
            n -= value;
        }
    }
    out
}

/// Word's letter numbering repeats the letter: a..z, aa..zz, aaa...
fn letters(n: u32) -> String {
    if n == 0 {
        return "0".into();
    }
    let letter = (b'a' + ((n - 1) % 26) as u8) as char;
    let count = ((n - 1) / 26 + 1).min(16) as usize;
    std::iter::repeat_n(letter, count).collect()
}

pub(crate) fn format_number(n: u32, fmt: &str) -> String {
    match fmt {
        "lowerLetter" => letters(n),
        "upperLetter" => letters(n).to_ascii_uppercase(),
        "lowerRoman" => roman(n),
        "upperRoman" => roman(n).to_ascii_uppercase(),
        "decimalZero" if n < 10 => format!("0{n}"),
        _ => n.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::xml::children_of_root;
    use super::*;

    fn els(xml: &str) -> Vec<El> {
        children_of_root(xml.as_bytes()).unwrap()
    }

    const STYLES: &str = r#"<w:styles>
      <w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="22"/><w:rFonts w:ascii="Calibri"/></w:rPr></w:rPrDefault></w:docDefaults>
      <w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:pPr><w:spacing w:after="160"/></w:pPr></w:style>
      <w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:rPr><w:b/><w:sz w:val="32"/><w:color w:val="2F5496"/></w:rPr></w:style>
      <w:style w:type="paragraph" w:styleId="Loop"><w:name w:val="Loop"/><w:basedOn w:val="Loop"/></w:style>
      <w:style w:type="character" w:styleId="Strong"><w:name w:val="Strong"/><w:rPr><w:b/></w:rPr></w:style>
      <w:style w:type="table" w:styleId="TableGrid"><w:name w:val="Table Grid"/><w:tblPr><w:tblBorders><w:top w:val="single"/></w:tblBorders></w:tblPr></w:style>
    </w:styles>"#;

    #[test]
    fn resolves_style_chains_over_document_defaults() {
        let styles = Styles::parse(&els(STYLES));
        let h1 = styles.para_style(Some("Heading1"));
        assert_eq!(h1.name, "heading 1");
        assert_eq!(heading_level(&h1.name, h1.para.outline), Some(1));
        assert_eq!(h1.run.size, Some(16.0));
        assert_eq!(h1.run.bold, Some(true));
        assert_eq!(h1.run.font.as_deref(), Some("Calibri"));
        assert_eq!(h1.run.color, Some(Some("#2f5496".into())));
        assert_eq!(h1.para.space_after, Some(8.0));
        // No pStyle means the default paragraph style.
        let normal = styles.para_style(None);
        assert_eq!(normal.name, "Normal");
        assert_eq!(heading_level(&normal.name, None), None);
        assert_eq!(normal.run.size, Some(11.0));
        // A cycle in basedOn terminates.
        assert_eq!(styles.para_style(Some("Loop")).name, "Loop");
        assert_eq!(styles.char_style("Strong").bold, Some(true));
        assert_eq!(styles.table_bordered("TableGrid"), Some(true));
    }

    #[test]
    fn direct_toggles_override_style_toggles() {
        let mut run = RunProps {
            bold: Some(true),
            ..Default::default()
        };
        let direct = RunProps::parse(
            &els(
                r#"<w:x><w:rPr><w:b w:val="0"/><w:i/><w:vertAlign w:val="superscript"/></w:rPr></w:x>"#,
            )[0],
        );
        run.over(&direct);
        assert_eq!(run.marks(), marks::ITALIC | marks::SUPERSCRIPT);
    }

    const NUMBERING: &str = r#"<w:numbering>
      <w:abstractNum w:abstractNumId="0">
        <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl>
        <w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%1.%2)"/></w:lvl>
      </w:abstractNum>
      <w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="&#xF0B7;"/></w:lvl></w:abstractNum>
      <w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>
      <w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num>
      <w:num w:numId="3"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="5"/></w:lvlOverride></w:num>
    </w:numbering>"#;

    #[test]
    fn exports_list_definitions_with_overrides() {
        let n = Numbering::parse(&els(NUMBERING));
        let defs = n.defs();
        assert_eq!(
            defs.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(),
            ["1", "2", "3"]
        );
        let one = &defs[0];
        assert_eq!(
            (one.levels[0].format.as_str(), one.levels[0].text.as_str()),
            ("decimal", "%1.")
        );
        assert_eq!(one.levels[1].text, "%1.%2)");
        assert_eq!(
            (one.levels[0].indent_left, one.levels[0].indent_first),
            (Some(36.0), Some(-18.0))
        );
        // An undefined level defaults to start 1.
        assert_eq!(one.levels[5].start, 1);
        assert_eq!(defs[1].levels[0].text, "•");
        assert_eq!(defs[2].levels[0].start, 5);
        assert!(n.has("3") && !n.has("9"));
    }

    #[test]
    fn formats_numbers_like_word() {
        assert_eq!(format_number(4, "upperRoman"), "IV");
        assert_eq!(format_number(1994, "lowerRoman"), "mcmxciv");
        assert_eq!(format_number(27, "lowerLetter"), "aa");
        assert_eq!(format_number(3, "decimalZero"), "03");
        assert_eq!(hex_color("auto"), None);
        assert_eq!(hex_color("FF0000"), Some("#ff0000".into()));
        assert_eq!(font_name("Evil\"; x").as_deref(), Some("Evil x"));
    }
}
