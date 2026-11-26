//! Pictures inserted in the editor, held until a save writes them into the
//! package. Bytes go to a private temporary directory (not memory) as soon as
//! they arrive; the editor shows them through the `asset` protocol
//! (`?staged=<id>`, owner-checked) and a save copies them into `word/media`.
//! Only formats every Word version opens are accepted (PNG, JPEG, GIF, BMP),
//! recognised by their bytes, not their name.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;

/// One picture.
pub(crate) const MAX_IMAGE_BYTES: u64 = 25 * 1024 * 1024;
/// Everything staged at once, across documents.
const MAX_TOTAL_BYTES: u64 = 512 * 1024 * 1024;
const MAX_ITEMS: usize = 1024;

#[derive(Debug, Clone)]
pub(crate) struct Staged {
    owner: String,
    pub path: PathBuf,
    pub ext: &'static str,
    pub mime: &'static str,
    size: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StagedInfo {
    pub id: String,
    /// Pixels.
    pub width: u32,
    pub height: u32,
    pub mime: &'static str,
}

#[derive(Default)]
pub struct Staging(Mutex<State>);

#[derive(Default)]
struct State {
    dir: Option<tempfile::TempDir>,
    items: HashMap<String, Staged>,
    total: u64,
}

/// The picture format of `bytes`, by signature.
pub(crate) fn sniff(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(("png", "image/png"))
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(("jpeg", "image/jpeg"))
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(("gif", "image/gif"))
    } else if bytes.starts_with(b"BM") && bytes.len() > 26 {
        Some(("bmp", "image/bmp"))
    } else {
        None
    }
}

fn be16(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_be_bytes(
        b.get(at..at + 2)?.try_into().ok()?,
    )))
}
fn le16(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_le_bytes(
        b.get(at..at + 2)?.try_into().ok()?,
    )))
}

/// Pixel size from the header of a sniffed picture.
pub(crate) fn dimensions(bytes: &[u8], ext: &str) -> Option<(u32, u32)> {
    let size = match ext {
        "png" => {
            let w = u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?);
            let h = u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?);
            (w, h)
        }
        "gif" => (le16(bytes, 6)?, le16(bytes, 8)?),
        "bmp" => {
            let w = i32::from_le_bytes(bytes.get(18..22)?.try_into().ok()?);
            let h = i32::from_le_bytes(bytes.get(22..26)?.try_into().ok()?);
            (w.unsigned_abs(), h.unsigned_abs())
        }
        "jpeg" => {
            // Walk the segments to the first start-of-frame.
            let mut i = 2;
            loop {
                if *bytes.get(i)? != 0xFF {
                    return None;
                }
                let marker = *bytes.get(i + 1)?;
                if marker == 0xFF {
                    i += 1;
                    continue;
                }
                let len = be16(bytes, i + 2)? as usize;
                let sof = matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC);
                if sof {
                    break (be16(bytes, i + 7)?, be16(bytes, i + 5)?);
                }
                if len < 2 {
                    return None;
                }
                i += 2 + len;
            }
        }
        _ => return None,
    };
    (size.0 > 0 && size.1 > 0 && size.0 <= 100_000 && size.1 <= 100_000).then_some(size)
}

fn random_id() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

impl Staging {
    pub fn stage(&self, owner: &str, bytes: &[u8]) -> Result<StagedInfo, String> {
        if bytes.len() as u64 > MAX_IMAGE_BYTES {
            return Err("pictures up to 25 MB can be added".into());
        }
        let (ext, mime) =
            sniff(bytes).ok_or("Word documents can hold PNG, JPEG, GIF or BMP pictures")?;
        let (width, height) =
            dimensions(bytes, ext).ok_or("the picture's size could not be read")?;
        let id = random_id()?;
        let mut state = self.0.lock().unwrap();
        if state.items.len() >= MAX_ITEMS || state.total + bytes.len() as u64 > MAX_TOTAL_BYTES {
            return Err("too many pictures are waiting to be saved".into());
        }
        if state.dir.is_none() {
            state.dir = Some(
                tempfile::Builder::new()
                    .prefix("terax-docx-")
                    .tempdir()
                    .map_err(|e| e.to_string())?,
            );
        }
        let path = state.dir.as_ref().expect("created above").path().join(&id);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| e.to_string())?;
        file.write_all(bytes).map_err(|e| e.to_string())?;
        state.total += bytes.len() as u64;
        state.items.insert(
            id.clone(),
            Staged {
                owner: owner.to_string(),
                path,
                ext,
                mime,
                size: bytes.len() as u64,
            },
        );
        Ok(StagedInfo {
            id,
            width,
            height,
            mime,
        })
    }

    /// Reads a picture file the user dropped or picked, then stages it.
    pub fn stage_path(&self, owner: &str, path: &Path) -> Result<StagedInfo, String> {
        let file = super::open_file(path)?;
        let mut bytes = Vec::new();
        file.take(MAX_IMAGE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        self.stage(owner, &bytes)
    }

    pub(crate) fn get(&self, owner: &str, id: &str) -> Option<Staged> {
        self.0
            .lock()
            .unwrap()
            .items
            .get(id)
            .filter(|s| s.owner == owner)
            .cloned()
    }

    pub fn release(&self, owner: &str, ids: &[String]) {
        let mut state = self.0.lock().unwrap();
        for id in ids {
            if state.items.get(id).is_some_and(|s| s.owner == owner) {
                if let Some(s) = state.items.remove(id) {
                    state.total = state.total.saturating_sub(s.size);
                    let _ = std::fs::remove_file(&s.path);
                }
            }
        }
    }

    /// Drops everything a closed window staged.
    pub fn release_owner(&self, owner: &str) {
        let ids: Vec<String> = self
            .0
            .lock()
            .unwrap()
            .items
            .iter()
            .filter(|(_, s)| s.owner == owner)
            .map(|(id, _)| id.clone())
            .collect();
        self.release(owner, &ids);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        out.extend_from_slice(&w.to_be_bytes());
        out.extend_from_slice(&h.to_be_bytes());
        out.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
        out
    }

    #[test]
    fn reads_formats_and_sizes_from_bytes() {
        assert_eq!(sniff(&png(3, 2)), Some(("png", "image/png")));
        assert_eq!(dimensions(&png(640, 480), "png"), Some((640, 480)));
        let gif = b"GIF89a\x20\x00\x10\x00rest".to_vec();
        assert_eq!(dimensions(&gif, "gif"), Some((32, 16)));
        // JPEG: SOI, an APP0 segment, then SOF0 with height 2, width 3.
        let jpeg = [
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00,
            0x02, 0x00, 0x03, 0x01, 0x01, 0x11, 0x00,
        ];
        assert_eq!(sniff(&jpeg), Some(("jpeg", "image/jpeg")));
        assert_eq!(dimensions(&jpeg, "jpeg"), Some((3, 2)));
        // A web page renamed .png is not a picture.
        assert_eq!(sniff(b"<html>"), None);
        assert_eq!(dimensions(&png(0, 5), "png"), None);
    }

    #[test]
    fn stages_to_disk_per_owner_and_releases() {
        let staging = Staging::default();
        assert!(staging.stage("main", b"<svg/>").is_err());
        let info = staging.stage("main", &png(4, 4)).unwrap();
        assert_eq!((info.width, info.height, info.mime), (4, 4, "image/png"));
        let staged = staging.get("main", &info.id).unwrap();
        assert_eq!(std::fs::read(&staged.path).unwrap(), png(4, 4));
        assert!(staging.get("other", &info.id).is_none());
        staging.release("other", std::slice::from_ref(&info.id));
        assert!(staged.path.exists());
        staging.release_owner("main");
        assert!(!staged.path.exists());
        assert!(staging.get("main", &info.id).is_none());
    }
}
