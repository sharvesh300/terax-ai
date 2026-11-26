//! A small owned element tree built from a streamed XML part.
//!
//! Parts are never held as text: the reader streams them, and only the
//! elements at `emit_depth` are materialized, one at a time, and handed to the
//! caller. For `document.xml` that is each child of `w:body`, so memory follows
//! the largest single paragraph or table rather than the whole document.
//! Names are local (prefix dropped): WordprocessingML producers do not reuse a
//! local name across the namespaces the converter reads.

use std::io::{self, BufRead, Read};
use std::ops::ControlFlow;

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

/// Deeper nesting is refused so the recursive converter cannot overflow.
const MAX_DEPTH: usize = 256;

/// Byte offsets of an element in its part: `<tag …>` is `start..open_end`,
/// `</tag>` is `close_start..end` (all equal to the tag for an empty element).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Span {
    pub start: u32,
    pub open_end: u32,
    pub close_start: u32,
    pub end: u32,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct El {
    pub name: Box<str>,
    pub attrs: Vec<(Box<str>, Box<str>)>,
    pub kids: Vec<Node>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Node {
    El(El),
    Text(String),
}

impl El {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| &**key == name)
            .map(|(_, value)| &**value)
    }

    pub fn children(&self) -> impl Iterator<Item = &El> {
        self.kids.iter().filter_map(|node| match node {
            Node::El(el) => Some(el),
            Node::Text(_) => None,
        })
    }

    pub fn child(&self, name: &str) -> Option<&El> {
        self.children().find(|el| &*el.name == name)
    }

    /// First element named `name` at any depth below this one (pre-order).
    pub fn find(&self, name: &str) -> Option<&El> {
        for child in self.children() {
            if &*child.name == name {
                return Some(child);
            }
            if let Some(found) = child.find(name) {
                return Some(found);
            }
        }
        None
    }

    /// `w:val` of the child `name`, the common shape of a property.
    pub fn val(&self, name: &str) -> Option<&str> {
        self.child(name).and_then(|el| el.attr("val"))
    }

    /// Same name, attributes and content, wherever the two sit in the part.
    pub fn same_content(&self, other: &El) -> bool {
        self.name == other.name
            && self.attrs == other.attrs
            && self.kids.len() == other.kids.len()
            && self.kids.iter().zip(&other.kids).all(|pair| match pair {
                (Node::El(a), Node::El(b)) => a.same_content(b),
                (Node::Text(a), Node::Text(b)) => a == b,
                _ => false,
            })
    }

    /// Every element below this one, pre-order.
    pub fn descendants(&self) -> Vec<&El> {
        let mut out = Vec::new();
        let mut stack: Vec<&El> = self.children().collect();
        stack.reverse();
        while let Some(el) = stack.pop() {
            out.push(el);
            let mark = stack.len();
            stack.extend(el.children());
            stack[mark..].reverse();
        }
        out
    }

    /// Concatenated character data of this element's own text children.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for node in &self.kids {
            if let Node::Text(text) = node {
                out.push_str(text);
            }
        }
        out
    }
}

/// Only these elements carry character data the converter reads; whitespace
/// and text anywhere else is dropped while the tree is built.
fn keeps_text(name: &str) -> bool {
    matches!(name, "t" | "delText" | "instrText")
}

fn local(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|&b| b == b':') {
        Some(i) => &name[i + 1..],
        None => name,
    }
}

fn utf8(bytes: &[u8]) -> Result<&str, String> {
    std::str::from_utf8(bytes).map_err(|_| "document XML is not UTF-8".to_string())
}

fn open_el(start: &BytesStart<'_>) -> Result<El, String> {
    let name = utf8(local(start.name().as_ref()))?.into();
    let mut attrs = Vec::new();
    for attr in start.attributes() {
        let attr = attr.map_err(|e| format!("invalid XML attribute: {e}"))?;
        let key = local(attr.key.as_ref());
        // Namespace declarations carry no document content.
        if attr.key.as_ref().starts_with(b"xmlns") {
            continue;
        }
        let value = attr
            .unescape_value()
            .map_err(|e| format!("invalid XML attribute: {e}"))?;
        attrs.push((utf8(key)?.into(), value.into_owned().into_boxed_str()));
    }
    Ok(El {
        name,
        attrs,
        kids: Vec::new(),
        span: Span::default(),
    })
}

fn predefined_entity(name: &[u8]) -> Option<char> {
    Some(match name {
        b"lt" => '<',
        b"gt" => '>',
        b"amp" => '&',
        b"apos" => '\'',
        b"quot" => '"',
        _ => return None,
    })
}

/// Streams `input`, materializing each element whose ancestor count is
/// `emit_depth` and passing it to `emit`. Ancestors above that depth are only
/// tracked by name (`path` is handed to `emit`). `emit` may stop the walk.
/// A `DOCTYPE` is refused outright: Office never writes one, and refusing it
/// shuts out entity expansion attacks.
pub(crate) fn stream<R: BufRead>(
    input: R,
    emit_depth: usize,
    mut emit: impl FnMut(&[Box<str>], El) -> Result<ControlFlow<()>, String>,
) -> Result<(), String> {
    let mut reader = Reader::from_reader(input);
    let config = reader.config_mut();
    config.expand_empty_elements = false;
    config.trim_text_start = false;
    config.trim_text_end = false;

    let mut path: Vec<Box<str>> = Vec::new();
    let mut open: Vec<El> = Vec::new();
    let mut buf = Vec::new();

    let push_text = |open: &mut Vec<El>, text: &str| {
        if let Some(top) = open.last_mut() {
            if keeps_text(&top.name) {
                match top.kids.last_mut() {
                    Some(Node::Text(prev)) => prev.push_str(text),
                    _ => top.kids.push(Node::Text(text.to_string())),
                }
            }
        }
    };

    let position = |reader: &Reader<R>| u32::try_from(reader.buffer_position()).ok();
    loop {
        buf.clear();
        let before = position(&reader).ok_or("document part is too large")?;
        let event = reader
            .read_event_into(&mut buf)
            .map_err(|e| format!("invalid document XML: {e}"))?;
        let after = position(&reader).ok_or("document part is too large")?;
        match event {
            Event::DocType(_) => return Err("document type declarations are refused".into()),
            Event::Start(start) => {
                if path.len() + open.len() >= MAX_DEPTH {
                    return Err("document XML is nested too deeply".into());
                }
                if path.len() < emit_depth {
                    path.push(utf8(local(start.name().as_ref()))?.into());
                } else {
                    let mut el = open_el(&start)?;
                    el.span.start = before;
                    el.span.open_end = after;
                    open.push(el);
                }
            }
            Event::Empty(start) => {
                if path.len() < emit_depth {
                    continue;
                }
                let mut el = open_el(&start)?;
                el.span = Span {
                    start: before,
                    open_end: after,
                    close_start: after,
                    end: after,
                };
                match open.last_mut() {
                    Some(parent) => parent.kids.push(Node::El(el)),
                    None => {
                        if emit(&path, el)?.is_break() {
                            return Ok(());
                        }
                    }
                }
            }
            Event::End(_) => {
                if let Some(mut el) = open.pop() {
                    el.span.close_start = before;
                    el.span.end = after;
                    match open.last_mut() {
                        Some(parent) => parent.kids.push(Node::El(el)),
                        None => {
                            if emit(&path, el)?.is_break() {
                                return Ok(());
                            }
                        }
                    }
                } else {
                    path.pop();
                }
            }
            Event::Text(text) => {
                if !open.is_empty() {
                    let text = text
                        .decode()
                        .map_err(|e| format!("invalid document XML: {e}"))?;
                    push_text(&mut open, &text);
                }
            }
            Event::CData(data) => {
                if !open.is_empty() {
                    push_text(&mut open, utf8(&data)?);
                }
            }
            Event::GeneralRef(reference) => {
                if open.is_empty() {
                    continue;
                }
                let ch = match reference
                    .resolve_char_ref()
                    .map_err(|e| format!("invalid document XML: {e}"))?
                {
                    Some(ch) => Some(ch),
                    None => predefined_entity(&reference),
                };
                // Undeclared entities cannot exist without a DTD; drop them.
                if let Some(ch) = ch {
                    push_text(&mut open, ch.encode_utf8(&mut [0; 4]));
                }
            }
            Event::Eof => return Ok(()),
            Event::Comment(_) | Event::Decl(_) | Event::PI(_) => {}
        }
    }
}

/// Builds every element at depth 1 (the children of the root) into a list:
/// for the small parts (styles, numbering, relationships, notes).
pub(crate) fn children_of_root<R: BufRead>(input: R) -> Result<Vec<El>, String> {
    let mut out = Vec::new();
    stream(input, 1, |_, el| {
        out.push(el);
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(out)
}

/// A reader that fails once more than `limit` bytes come through, so a part
/// whose header lies about its size still cannot inflate without bound.
pub(crate) struct Bounded<R> {
    inner: R,
    left: u64,
}

impl<R> Bounded<R> {
    pub fn new(inner: R, limit: u64) -> Self {
        Self { inner, left: limit }
    }
}

impl<R: Read> Read for Bounded<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.left == 0 {
            let mut probe = [0u8; 1];
            return match self.inner.read(&mut probe)? {
                0 => Ok(0),
                _ => Err(io::Error::other("document part exceeds its size limit")),
            };
        }
        let want = buf.len().min(self.left.min(usize::MAX as u64) as usize);
        let n = self.inner.read(&mut buf[..want])?;
        self.left -= n as u64;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roots(xml: &str) -> Result<Vec<El>, String> {
        children_of_root(xml.as_bytes())
    }

    #[test]
    fn builds_local_names_attributes_and_kept_text() {
        let els = roots(
            r#"<w:document xmlns:w="x"><w:p w:rsid="1"><w:r><w:t xml:space="preserve"> a &amp; &#x42; </w:t></w:r>
            </w:p></w:document>"#,
        )
        .unwrap();
        assert_eq!(els.len(), 1);
        let p = &els[0];
        assert_eq!(&*p.name, "p");
        assert_eq!(p.attr("rsid"), Some("1"));
        // Whitespace between elements outside w:t is dropped.
        assert_eq!(p.kids.len(), 1);
        let t = p.find("t").unwrap();
        assert_eq!(t.text(), " a & B ");
        assert_eq!(t.attr("space"), Some("preserve"));
    }

    #[test]
    fn refuses_doctype_and_deep_nesting() {
        let err = roots(r#"<!DOCTYPE x [<!ENTITY a "b">]><x><p>&a;</p></x>"#).unwrap_err();
        assert!(err.contains("document type"), "{err}");
        let deep = format!("<r>{}{}</r>", "<a>".repeat(300), "</a>".repeat(300));
        assert!(roots(&deep).unwrap_err().contains("deeply"));
    }

    #[test]
    fn streams_body_children_one_at_a_time_and_can_stop() {
        let xml = "<d><b><p n='1'/><p n='2'><r/></p><p n='3'/></b></d>";
        let mut seen = Vec::new();
        stream(xml.as_bytes(), 2, |path, el| {
            assert_eq!(path.iter().map(|s| &**s).collect::<Vec<_>>(), ["d", "b"]);
            seen.push(el.attr("n").unwrap().to_string());
            Ok(if seen.len() == 2 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            })
        })
        .unwrap();
        assert_eq!(seen, ["1", "2"]);
    }

    #[test]
    fn bounded_reader_fails_past_its_limit() {
        let mut ok = Bounded::new(&b"abcd"[..], 4);
        let mut out = Vec::new();
        ok.read_to_end(&mut out).unwrap();
        assert_eq!(out, b"abcd");
        let mut over = Bounded::new(&b"abcde"[..], 4);
        assert!(over.read_to_end(&mut Vec::new()).is_err());
    }
}
