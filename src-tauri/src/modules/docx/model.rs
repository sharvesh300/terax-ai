//! The document model sent to the view and the editor. Mirrored by
//! `src/modules/document/lib/types.ts`.
//!
//! Formatting is split the way Word stores it, so the editor can change a
//! paragraph's style and have its text follow: each paragraph names its style
//! (looked up in `Document::styles`, resolved here through `basedOn` and the
//! document defaults) and carries only its direct overrides; each run carries
//! only what its character style and direct formatting add. Sizes are points,
//! colours `#rrggbb`, defaults are omitted from the JSON.
//!
//! Editing identity: `src` fields are the byte offset of the element in
//! `word/document.xml`. A save re-parses the same bytes (verified by hash) and
//! looks elements up by offset, so the frontend never supplies XML or spans
//! that are trusted. Content from other parts (notes) has no `src`.

use serde::{Deserialize, Serialize};

/// Run formatting bits (`RunLook::marks`, `Run::on`, `Run::off`).
pub mod marks {
    pub const BOLD: u16 = 1;
    pub const ITALIC: u16 = 1 << 1;
    pub const UNDERLINE: u16 = 1 << 2;
    pub const STRIKE: u16 = 1 << 3;
    pub const SUPERSCRIPT: u16 = 1 << 4;
    pub const SUBSCRIPT: u16 = 1 << 5;
    pub const SMALL_CAPS: u16 = 1 << 6;
    pub const CAPS: u16 = 1 << 7;
    /// Tracked insertion.
    pub const INSERTED: u16 = 1 << 8;
    /// Tracked deletion.
    pub const DELETED: u16 = 1 << 9;
    /// The toggles the editor sets.
    pub const EDITABLE: u16 = BOLD | ITALIC | UNDERLINE | STRIKE | SUPERSCRIPT | SUBSCRIPT;
}

fn is_false(value: &bool) -> bool {
    !*value
}
fn is_zero_u16(value: &u16) -> bool {
    *value == 0
}
fn is_one(value: &u16) -> bool {
    *value == 1
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub page: Page,
    /// Body text size in points (for layout estimates).
    pub default_size: f32,
    /// The paragraph style of paragraphs that name none.
    pub default_style: String,
    pub styles: Vec<StyleInfo>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub numbering: Vec<NumDef>,
    pub blocks: Vec<Block>,
    /// Footnotes and endnotes in reference order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Note>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Link>,
    /// The document was longer than the viewer's limits and was cut short.
    #[serde(skip_serializing_if = "is_false")]
    pub truncated: bool,
}

#[derive(Debug, Serialize, PartialEq, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub width: f32,
    pub margin_left: f32,
    pub margin_right: f32,
}

impl Default for Page {
    /// US Letter with Word's one-inch margins.
    fn default() -> Self {
        Self {
            width: 612.0,
            margin_left: 72.0,
            margin_right: 72.0,
        }
    }
}

/// A paragraph style, resolved through its `basedOn` chain and the defaults.
#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StyleInfo {
    pub id: String,
    pub name: String,
    /// 1 to 6 for headings (Title maps to 1).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heading: Option<u8>,
    /// Style of the paragraph Enter starts after this one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    pub para: ParaLook,
    pub run: RunLook,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub num: Option<ListRef>,
}

/// Paragraph layout; in a paragraph, only what it sets directly.
#[derive(Debug, Default, Serialize, PartialEq, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ParaLook {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<Align>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indent_left: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indent_right: Option<f32>,
    /// First-line indent; negative for a hanging indent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indent_first: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space_before: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space_after: Option<f32>,
    /// Line height as a multiple of the font size (`auto` spacing only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_height: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shade: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page_break_before: Option<bool>,
}

/// Run formatting of a paragraph style, fully resolved.
#[derive(Debug, Default, Serialize, PartialEq, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RunLook {
    #[serde(skip_serializing_if = "is_zero_u16")]
    pub marks: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highlight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum Align {
    Left,
    Center,
    Right,
    Justify,
}

impl Align {
    pub fn word(self) -> &'static str {
        match self {
            Align::Left => "left",
            Align::Center => "center",
            Align::Right => "right",
            Align::Justify => "both",
        }
    }
}

/// A list instance (`w:num`) and level.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ListRef {
    pub id: String,
    pub level: u8,
}

/// A list instance with its levels; markers are counted by the frontend.
#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NumDef {
    pub id: String,
    pub levels: Vec<NumLevel>,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NumLevel {
    /// `decimal`, `bullet`, `lowerLetter`, `upperRoman`, `none`, ...
    pub format: String,
    /// `%1.`-style template; for bullets, the bullet itself.
    pub text: String,
    pub start: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indent_left: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indent_first: Option<f32>,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Link {
    pub id: u32,
    /// Only http(s) and mailto targets; others (and in-document anchors)
    /// keep their link in the file but are not followed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Block {
    Paragraph(Paragraph),
    Table(Table),
    /// A content control or other wrapper shown as its content and kept whole.
    Group(Group),
}

#[derive(Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Paragraph {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub src: Option<u32>,
    /// Shown but not editable (fields, tracked changes, ...).
    #[serde(skip_serializing_if = "is_false")]
    pub locked: bool,
    pub style: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub num: Option<ListRef>,
    /// Direct paragraph formatting.
    #[serde(flatten)]
    pub look: ParaLook,
    pub inlines: Vec<Inline>,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Inline {
    Text(Run),
    Break {
        #[serde(skip_serializing_if = "is_false")]
        page: bool,
    },
    Tab,
    Image(Image),
    /// A footnote or endnote reference.
    NoteRef {
        mark: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        src: Option<u32>,
    },
    /// Content the viewer does not lay out (equations, text boxes, charts),
    /// shown as a labelled chip with its text.
    Opaque {
        label: String,
        #[serde(skip_serializing_if = "String::is_empty")]
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        src: Option<u32>,
    },
}

impl Inline {
    /// The run kept verbatim on save for an inline the editor cannot change.
    pub fn raw_src(&self) -> Option<u32> {
        match self {
            Inline::Image(image) => image.src,
            Inline::NoteRef { src, .. } | Inline::Opaque { src, .. } => *src,
            _ => None,
        }
    }
}

/// A run of text: only what its character style and direct formatting set
/// over the paragraph style.
#[derive(Debug, Default, Serialize, PartialEq, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub text: String,
    /// Toggles set on.
    #[serde(skip_serializing_if = "is_zero_u16")]
    pub on: u16,
    /// Toggles set off (overriding the paragraph style).
    #[serde(skip_serializing_if = "is_zero_u16")]
    pub off: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highlight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// `Link::id`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<u32>,
    /// The run whose properties this text keeps when its paragraph is saved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub src: Option<u32>,
}

impl Run {
    /// Same formatting, so the two can render as one span.
    pub fn same_format(&self, other: &Run) -> bool {
        self.on == other.on
            && self.off == other.off
            && self.size == other.size
            && self.color == other.color
            && self.highlight == other.highlight
            && self.font == other.font
            && self.link == other.link
    }
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Image {
    /// Package part name, e.g. `word/media/image1.png`.
    pub part: String,
    pub width: f32,
    pub height: f32,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub alt: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub src: Option<u32>,
}

#[derive(Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Table {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub src: Option<u32>,
    /// Shown but not editable (its rows or cells sit in wrappers, it is
    /// nested in another table, ...).
    #[serde(skip_serializing_if = "is_false")]
    pub locked: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub col_widths: Vec<f32>,
    #[serde(skip_serializing_if = "is_false")]
    pub bordered: bool,
    pub rows: Vec<Row>,
}

#[derive(Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    #[serde(skip_serializing_if = "is_false")]
    pub header: bool,
    pub cells: Vec<Cell>,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Cell {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub src: Option<u32>,
    #[serde(skip_serializing_if = "is_one")]
    pub col_span: u16,
    #[serde(skip_serializing_if = "is_one")]
    pub row_span: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shade: Option<String>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub src: Option<u32>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub mark: String,
    #[serde(skip_serializing_if = "is_false")]
    pub endnote: bool,
    pub blocks: Vec<Block>,
}
