//! The OPC package (the zip) behind a Word document: bounded part reads,
//! relationship lookup and part-name resolution. Nothing is extracted to
//! disk; parts are inflated straight into the XML reader, each under a size
//! cap that does not trust the zip headers.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read, Seek};

use zip::ZipArchive;

use super::xml::{children_of_root, Bounded, El};

/// More entries than any real document has; bounds central-directory work.
pub(crate) const MAX_ENTRIES: usize = 20_000;
/// The main document part, inflated.
pub(crate) const MAX_DOCUMENT_BYTES: u64 = 128 * 1024 * 1024;
/// Styles, numbering, relationships and notes, each.
pub(crate) const MAX_AUX_BYTES: u64 = 32 * 1024 * 1024;
/// A media part served to the viewer.
pub(crate) const MAX_MEDIA_BYTES: u64 = 48 * 1024 * 1024;

pub(crate) struct Package<R> {
    zip: ZipArchive<R>,
}

/// Why a file that is not a usable Word package was refused.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NotAPackage {
    /// OLE compound file: a legacy `.doc`, or an encrypted `.docx`.
    Compound,
    /// Not a zip, or a zip without a Word main document.
    NotWord,
}

const OLE_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

pub(crate) fn sniff(file: &mut File) -> std::io::Result<Option<NotAPackage>> {
    let mut head = [0u8; 8];
    let n = file.read(&mut head)?;
    file.rewind()?;
    Ok(if n == 8 && head == OLE_MAGIC {
        Some(NotAPackage::Compound)
    } else if n < 4 || &head[..4] != b"PK\x03\x04" {
        Some(NotAPackage::NotWord)
    } else {
        None
    })
}

#[derive(Debug, Clone)]
pub(crate) struct Rel {
    pub kind: String,
    pub target: String,
    pub external: bool,
}

/// Relationships of one part, keyed by id.
pub(crate) type Rels = HashMap<String, Rel>;

impl<R: Read + Seek> Package<R> {
    pub fn open(reader: R) -> Result<Self, String> {
        let zip =
            ZipArchive::new(reader).map_err(|e| format!("not a valid document package: {e}"))?;
        if zip.len() > MAX_ENTRIES {
            return Err("document package has too many entries".into());
        }
        Ok(Self { zip })
    }

    /// Every part name in the package.
    pub fn names(&self) -> std::collections::HashSet<String> {
        self.zip
            .file_names_raw()
            .map(|n| String::from_utf8_lossy(n).into_owned())
            .collect()
    }

    pub fn has(&self, part: &str) -> bool {
        self.zip.index_for_name(part).is_some()
    }

    /// Streams `part` into `read`, failing past `limit` inflated bytes.
    pub fn with_part<T>(
        &mut self,
        part: &str,
        limit: u64,
        read: impl FnOnce(&mut dyn std::io::BufRead) -> Result<T, String>,
    ) -> Result<T, String> {
        let file = self
            .zip
            .by_name(part)
            .map_err(|e| format!("cannot read {part}: {e}"))?;
        if file.is_dir() {
            return Err(format!("{part} is not a file"));
        }
        let mut reader = BufReader::with_capacity(64 * 1024, Bounded::new(file, limit));
        read(&mut reader)
    }

    pub fn read_bytes(&mut self, part: &str, limit: u64) -> Result<Vec<u8>, String> {
        self.with_part(part, limit, |reader| {
            let mut out = Vec::new();
            reader.read_to_end(&mut out).map_err(|e| e.to_string())?;
            Ok(out)
        })
    }

    /// Top-level elements of a small part, or none when it is absent.
    pub fn small_part(&mut self, part: Option<&str>) -> Result<Vec<El>, String> {
        match part {
            Some(part) if self.has(part) => {
                self.with_part(part, MAX_AUX_BYTES, |r| children_of_root(r))
            }
            _ => Ok(Vec::new()),
        }
    }

    /// Relationships of `part` (`""` for the package's own).
    pub fn rels(&mut self, part: &str) -> Result<Rels, String> {
        let rels_name = rels_part(part);
        let mut out = Rels::new();
        for el in self.small_part(Some(&rels_name))? {
            if &*el.name != "Relationship" {
                continue;
            }
            let (Some(id), Some(kind), Some(target)) =
                (el.attr("Id"), el.attr("Type"), el.attr("Target"))
            else {
                continue;
            };
            let external = el.attr("TargetMode") == Some("External");
            let target = if external {
                target.to_string()
            } else {
                match resolve(part, target) {
                    Some(t) => t,
                    None => continue,
                }
            };
            out.insert(
                id.to_string(),
                Rel {
                    kind: kind.to_string(),
                    target,
                    external,
                },
            );
        }
        Ok(out)
    }

    /// The main document part named by the package relationships.
    pub fn main_part(&mut self) -> Result<String, NotAPackage> {
        let rels = self.rels("").map_err(|_| NotAPackage::NotWord)?;
        let main = rels
            .values()
            .find(|r| !r.external && r.kind.ends_with("/officeDocument"))
            .map(|r| r.target.clone())
            .ok_or(NotAPackage::NotWord)?;
        if !self.has(&main) {
            return Err(NotAPackage::NotWord);
        }
        Ok(main)
    }
}

/// The first internal target of the relationship type ending in `suffix`.
pub(crate) fn target_of<'a>(rels: &'a Rels, suffix: &str) -> Option<&'a str> {
    rels.values()
        .find(|r| !r.external && r.kind.ends_with(suffix))
        .map(|r| r.target.as_str())
}

pub(crate) fn rels_part(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((dir, name)) => format!("{dir}/_rels/{name}.rels"),
        None if part.is_empty() => "_rels/.rels".into(),
        None => format!("_rels/{part}.rels"),
    }
}

/// Resolves a relationship target against the directory of its source part,
/// to a package part name (no leading slash). Targets that climb out of the
/// package root are refused.
pub(crate) fn resolve(source: &str, target: &str) -> Option<String> {
    let target = target.split(['#', '?']).next().unwrap_or("");
    if target.is_empty() || target.contains('\\') || target.contains(':') {
        return None;
    }
    let decoded = percent_encoding::percent_decode_str(target)
        .decode_utf8()
        .ok()?;
    let mut segments: Vec<&str> = if decoded.starts_with('/') {
        Vec::new()
    } else {
        let dir = source.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        dir.split('/').filter(|s| !s.is_empty()).collect()
    };
    for segment in decoded.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop()?;
            }
            s => segments.push(s),
        }
    }
    (!segments.is_empty()).then(|| segments.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_targets_inside_the_package_only() {
        assert_eq!(
            resolve("word/document.xml", "media/a.png").as_deref(),
            Some("word/media/a.png")
        );
        assert_eq!(
            resolve("word/document.xml", "/word/x.xml").as_deref(),
            Some("word/x.xml")
        );
        assert_eq!(
            resolve("word/document.xml", "../customXml/i.xml").as_deref(),
            Some("customXml/i.xml")
        );
        assert_eq!(
            resolve("", "word/document.xml").as_deref(),
            Some("word/document.xml")
        );
        assert_eq!(
            resolve("word/document.xml", "media/a%20b.png").as_deref(),
            Some("word/media/a b.png")
        );
        assert_eq!(resolve("word/document.xml", "../../etc/passwd"), None);
        assert_eq!(resolve("word/document.xml", "C:/x.png"), None);
        assert_eq!(
            rels_part("word/document.xml"),
            "word/_rels/document.xml.rels"
        );
        assert_eq!(rels_part(""), "_rels/.rels");
    }
}
