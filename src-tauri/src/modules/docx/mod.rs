//! Word documents (`.docx`, `.dotx`, `.docm`, `.dotm`) for the document view.
//!
//! `docx_open` reads the package in place and returns a resolved, compact
//! model (`model.rs`); nothing stays resident here once it returns, so an open
//! document costs no backend memory. Images are not part of the model: the
//! view asks for each one through the `asset` protocol with a grant for the
//! document file (`fs/assets.rs`), which reads that single part on demand.
//!
//! Safety: the zip is never extracted, entry count and every inflated part are
//! bounded (`package.rs`), XML with a DOCTYPE is refused (no entity
//! expansion), part names resolve inside the package only, linked (external)
//! images are never fetched, and only http(s)/mailto links are kept.

mod convert;
mod model;
mod package;
mod save;
mod stage;
mod styles;
mod xml;

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{Read, Seek};
use std::ops::ControlFlow;
use std::path::Path;
use std::time::UNIX_EPOCH;

use serde::Serialize;

use crate::modules::workspace::{resolve_path, WorkspaceEnv};
use convert::Converter;
pub use model::Document;
use package::{target_of, NotAPackage, Package};
pub use stage::Staging;
use styles::{Numbering, Styles};

/// Files larger than this are not opened (the package is read in place, so
/// this bounds the central directory rather than memory).
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DocxOpen {
    Ready {
        document: Document,
        mtime: u64,
        size: u64,
        /// Digest of `word/document.xml` as parsed; a save must match it.
        hash: String,
        /// Whether the editor may change it (not cut short by the limits).
        editable: bool,
    },
    /// `legacy`: an OLE file (a binary `.doc`, or a password-protected
    /// document); `notWord`: not a Word package.
    Unsupported {
        reason: &'static str,
    },
    TooLarge {
        size: u64,
        limit: u64,
    },
}

pub(crate) fn is_document_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .is_some_and(|e| matches!(e.as_str(), "docx" | "docm" | "dotx" | "dotm"))
}

#[tauri::command]
pub async fn docx_open(path: String, workspace: Option<WorkspaceEnv>) -> Result<DocxOpen, String> {
    crate::modules::fs::blocking(move || {
        let workspace = WorkspaceEnv::from_option(workspace);
        open_path(&resolve_path(&path, &workspace))
    })
    .await
}

/// Saves the editor's document over the file it was opened from.
#[tauri::command]
pub async fn docx_save(
    app: tauri::AppHandle,
    path: String,
    workspace: Option<WorkspaceEnv>,
    expected: save::Expected,
    doc: save::SaveDoc,
    force: Option<bool>,
    webview: tauri::Webview,
) -> Result<save::DocxSave, String> {
    use tauri::{Emitter, Manager};
    let display = path.clone();
    let owner = webview.label().to_owned();
    let staging_app = app.clone();
    let result = crate::modules::fs::blocking(move || {
        let workspace = WorkspaceEnv::from_option(workspace);
        let target = resolve_path(&path, &workspace);
        if !is_document_path(&target) {
            return Err("only Word documents can be saved here".into());
        }
        let staging = staging_app.state::<Staging>();
        let ids = save::staged_ids(&doc);
        let mut pictures = save::Pictures::new();
        for id in &ids {
            let staged = staging
                .get(&owner, id)
                .ok_or("a picture added to the document is no longer available; insert it again")?;
            pictures.insert(
                id.clone(),
                save::NewPicture {
                    ext: staged.ext,
                    mime: staged.mime,
                    path: staged.path,
                },
            );
        }
        let result = save::save_path(&target, &expected, &doc, &pictures, force.unwrap_or(false))?;
        if matches!(result, save::DocxSave::Saved { .. }) {
            staging.release(&owner, &ids);
        }
        Ok(result)
    })
    .await?;
    if matches!(result, save::DocxSave::Saved { .. }) {
        let _ = app.emit(
            "fs:file-written",
            serde_json::json!({ "path": display, "source": "document" }),
        );
    }
    Ok(result)
}

/// Stages a pasted or picked picture (raw request body) for insertion.
#[tauri::command]
pub async fn docx_stage_image(
    app: tauri::AppHandle,
    webview: tauri::Webview,
    request: tauri::ipc::Request<'_>,
) -> Result<stage::StagedInfo, String> {
    use tauri::Manager;
    let bytes = crate::modules::ipc_body::bytes_of(
        request.body(),
        stage::MAX_IMAGE_BYTES as usize,
        crate::modules::ipc_body::JSON_FALLBACK_MAX_BYTES,
    )?
    .into_owned();
    let owner = webview.label().to_owned();
    crate::modules::fs::blocking(move || app.state::<Staging>().stage(&owner, &bytes)).await
}

/// Stages a picture file the user dropped on the editor.
#[tauri::command]
pub async fn docx_stage_image_path(
    app: tauri::AppHandle,
    webview: tauri::Webview,
    path: String,
    workspace: Option<WorkspaceEnv>,
) -> Result<stage::StagedInfo, String> {
    use tauri::Manager;
    let owner = webview.label().to_owned();
    crate::modules::fs::blocking(move || {
        let target = resolve_path(&path, &WorkspaceEnv::from_option(workspace));
        app.state::<Staging>().stage_path(&owner, &target)
    })
    .await
}

/// Forgets staged pictures an editor no longer shows.
#[tauri::command]
pub fn docx_release_images(
    state: tauri::State<Staging>,
    webview: tauri::Webview,
    ids: Vec<String>,
) {
    state.release(webview.label(), &ids);
}

/// A staged picture for the `asset` protocol (`?staged=<id>`), owner-checked.
pub(crate) fn staged_image(
    state: &Staging,
    owner: &str,
    id: &str,
) -> Option<(Vec<u8>, &'static str)> {
    let staged = state.get(owner, id)?;
    let bytes = std::fs::read(&staged.path).ok()?;
    Some((bytes, staged.mime))
}

pub(crate) fn open_file(path: &Path) -> Result<File, String> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    // A FIFO swapped in after a metadata check must not block open().
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("only regular files can be opened as documents".into());
    }
    Ok(file)
}

pub(crate) fn open_path(path: &Path) -> Result<DocxOpen, String> {
    let mut file = open_file(path)?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    let size = meta.len();
    if size > MAX_FILE_BYTES {
        return Ok(DocxOpen::TooLarge {
            size,
            limit: MAX_FILE_BYTES,
        });
    }
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    if let Some(not) = package::sniff(&mut file).map_err(|e| e.to_string())? {
        return Ok(unsupported(not));
    }
    let mut hash = 0;
    Ok(match read_document_hashed(file, &mut hash)? {
        Ok(document) => DocxOpen::Ready {
            editable: !document.truncated,
            document,
            mtime,
            size,
            hash: format!("{hash:016x}"),
        },
        Err(not) => unsupported(not),
    })
}

fn unsupported(not: NotAPackage) -> DocxOpen {
    DocxOpen::Unsupported {
        reason: match not {
            NotAPackage::Compound => "legacy",
            NotAPackage::NotWord => "notWord",
        },
    }
}

/// The parsed small parts a conversion needs.
pub(crate) struct Parts {
    pub main: String,
    pub rels: package::Rels,
    pub styles: Styles,
    pub numbering: Numbering,
}

pub(crate) fn read_parts<R: Read + Seek>(
    pkg: &mut Package<R>,
) -> Result<Result<Parts, NotAPackage>, String> {
    let main = match pkg.main_part() {
        Ok(main) => main,
        Err(not) => return Ok(Err(not)),
    };
    let rels = pkg.rels(&main)?;
    let styles = Styles::parse(&pkg.small_part(target_of(&rels, "/styles"))?);
    let numbering = Numbering::parse(&pkg.small_part(target_of(&rels, "/numbering"))?);
    Ok(Ok(Parts {
        main,
        rels,
        styles,
        numbering,
    }))
}

/// The styles a document's model lists: those its paragraphs use, the usual
/// ones for the style menu, and the styles Enter moves to from those.
fn style_table(styles: &Styles, used: &BTreeSet<String>) -> Vec<model::StyleInfo> {
    let mut ids: BTreeSet<String> = used.clone();
    ids.insert(styles.default_id());
    ids.extend(styles.menu_ids());
    let mut infos: Vec<model::StyleInfo> = Vec::new();
    let mut pending: Vec<String> = ids.into_iter().collect();
    let mut seen = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id.clone()) || seen.len() > 500 {
            continue;
        }
        let info = styles.info(&id);
        if let Some(next) = &info.next {
            pending.push(next.clone());
        }
        infos.push(info);
    }
    infos.sort_by(|a, b| a.id.cmp(&b.id));
    infos
}

/// Parses a Word package into the model. `hash` receives a digest of the
/// main document part as read, which a save checks before splicing.
pub(crate) fn read_document_hashed<R: Read + Seek>(
    reader: R,
    hash: &mut u64,
) -> Result<Result<Document, NotAPackage>, String> {
    let Ok(mut pkg) = Package::open(reader) else {
        return Ok(Err(NotAPackage::NotWord));
    };
    let parts = match read_parts(&mut pkg)? {
        Ok(parts) => parts,
        Err(not) => return Ok(Err(not)),
    };

    let mut conv = Converter::new(&parts.styles, &parts.numbering, &parts.rels);
    let mut blocks = Vec::new();
    pkg.with_part(&parts.main, package::MAX_DOCUMENT_BYTES, |reader| {
        let mut hashing = save::Hashing::new(reader);
        let result = xml::stream(&mut hashing, 2, |path, el| {
            if path.get(1).map(|s| &**s) == Some("body") {
                conv.block(&el, convert::Place::Body, &mut blocks);
            }
            Ok(if conv.truncated {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            })
        });
        *hash = hashing.finish();
        result
    })?;

    let notes = if conv.note_refs().is_empty() {
        Vec::new()
    } else {
        let wants_end = conv.note_refs().iter().any(|(_, end, _)| *end);
        let wants_foot = conv.note_refs().iter().any(|(_, end, _)| !*end);
        let footnotes = if wants_foot {
            pkg.small_part(target_of(&parts.rels, "/footnotes"))?
        } else {
            Vec::new()
        };
        let endnotes = if wants_end {
            pkg.small_part(target_of(&parts.rels, "/endnotes"))?
        } else {
            Vec::new()
        };
        conv.notes(&footnotes, &endnotes)
    };

    let truncated = conv.truncated;
    let page = conv.page;
    let styles = style_table(&parts.styles, &conv.used_styles);
    Ok(Ok(Document {
        page,
        default_size: parts.styles.doc_run.size.unwrap_or(10.0),
        default_style: parts.styles.default_id(),
        styles,
        numbering: parts.numbering.defs(),
        truncated,
        blocks,
        notes,
        links: conv.into_links(),
    }))
}

/// Parses a Word package into the model.
#[cfg(test)]
pub(crate) fn read_document<R: Read + Seek>(
    reader: R,
) -> Result<Result<Document, NotAPackage>, String> {
    read_document_hashed(reader, &mut 0)
}

/// One image part of the document at `path`, for the asset protocol.
pub(crate) fn read_media(path: &Path, part: &str) -> Result<(Vec<u8>, &'static str), String> {
    let mime = convert::image_mime(part).ok_or("not an image part")?;
    if part.starts_with('/') || part.split('/').any(|s| s == ".." || s.is_empty()) {
        return Err("invalid part name".into());
    }
    let mut pkg = Package::open(open_file(path)?)?;
    if !pkg.has(part) {
        return Err("no such part".into());
    }
    Ok((pkg.read_bytes(part, package::MAX_MEDIA_BYTES)?, mime))
}

#[cfg(test)]
mod save_tests;
#[cfg(test)]
pub(crate) mod tests;
