use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tauri::http::{Request, Response};
use tauri::{Manager, Runtime, UriSchemeContext, UriSchemeResponder};

use crate::modules::docx::is_document_path;
use crate::modules::workspace::{resolve_path, WorkspaceEnv};

#[derive(Clone)]
struct Grant {
    owner: String,
    root: PathBuf,
    directory: bool,
    workspace: WorkspaceEnv,
}

#[derive(Default)]
pub struct AssetGrants(Mutex<GrantState>);

#[derive(Default)]
struct GrantState {
    grants: HashMap<String, Grant>,
    generations: HashMap<String, u64>,
}

impl AssetGrants {
    pub fn revoke_owner(&self, owner: &str) {
        let mut state = self.0.lock().unwrap();
        *state.generations.entry(owner.into()).or_default() += 1;
        state.grants.retain(|_, grant| grant.owner != owner);
    }

    fn generation(&self, owner: &str) -> u64 {
        *self.0.lock().unwrap().generations.get(owner).unwrap_or(&0)
    }

    fn grant(
        &self,
        owner: String,
        path: &str,
        workspace: WorkspaceEnv,
        generation: u64,
    ) -> Result<String, String> {
        let root =
            std::fs::canonicalize(resolve_path(path, &workspace)).map_err(|e| e.to_string())?;
        let directory = root.is_dir();
        if directory {
            super::read_policy::readable(&root)?;
        }
        if !directory && media_type(&root).is_none() && !is_document_path(&root) {
            return Err("only media files can be granted".into());
        }
        let mut state = self.0.lock().unwrap();
        if *state.generations.get(&owner).unwrap_or(&0) != generation {
            return Err("media view was unloaded".into());
        }
        let grants = &mut state.grants;
        if grants.len() >= 1024 {
            return Err("too many active media grants".into());
        }
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
        let token = bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        grants.insert(
            token.clone(),
            Grant {
                owner,
                root,
                directory,
                workspace,
            },
        );
        Ok(token)
    }
}

#[tauri::command]
pub async fn asset_grant(
    app: tauri::AppHandle,
    webview: tauri::Webview,
    path: String,
    workspace: Option<WorkspaceEnv>,
) -> Result<String, String> {
    let owner = webview.label().to_owned();
    let generation = app.state::<AssetGrants>().generation(&owner);
    super::blocking(move || {
        app.state::<AssetGrants>().grant(
            owner,
            &path,
            WorkspaceEnv::from_option(workspace),
            generation,
        )
    })
    .await
}

#[tauri::command]
pub fn asset_revoke(state: tauri::State<AssetGrants>, webview: tauri::Webview, token: String) {
    let mut state = state.0.lock().unwrap();
    let grants = &mut state.grants;
    if grants
        .get(&token)
        .is_some_and(|grant| grant.owner == webview.label())
    {
        grants.remove(&token);
    }
}

/// Largest byte range one `asset_pdf_read` returns. The viewer asks for
/// 128 KiB chunks and merges neighbours, so this only bounds a request.
const PDF_READ_MAX: u64 = 4 * 1024 * 1024;

#[derive(serde::Serialize, Debug, PartialEq)]
pub struct PdfStat {
    pub size: u64,
    pub mtime: u64,
}

/// Opens the PDF a file grant names. A PDF is read through IPC in ranges
/// (never through the asset protocol, whose responses a page cannot fetch),
/// so the viewer holds only the parts it has drawn. Directory grants never
/// reach a PDF this way: the user opened this file.
fn granted_pdf(
    grants: &AssetGrants,
    owner: &str,
    token: &str,
) -> Result<(File, PdfStat), String> {
    let grant = grants
        .0
        .lock()
        .unwrap()
        .grants
        .get(token)
        .filter(|grant| grant.owner == owner && !grant.directory)
        .cloned()
        .ok_or("invalid grant")?;
    if media_type(&grant.root) != Some("application/pdf") {
        return Err("grant is not a PDF".into());
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(&grant.root).map_err(|e| e.to_string())?;
    if !within(&opened_path(&file)?, &grant) {
        return Err("opened asset escaped its grant".into());
    }
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("asset is not a regular file".into());
    }
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    Ok((
        file,
        PdfStat {
            size: meta.len(),
            mtime,
        },
    ))
}

fn read_pdf_range(
    grants: &AssetGrants,
    owner: &str,
    token: &str,
    expected: &PdfStat,
    offset: u64,
    length: u64,
) -> Result<Vec<u8>, String> {
    let (mut file, stat) = granted_pdf(grants, owner, token)?;
    // Bytes from two versions of a file would corrupt the parse silently.
    if stat != *expected {
        return Err("changed".into());
    }
    if length > PDF_READ_MAX || offset.checked_add(length).is_none_or(|end| end > stat.size) {
        return Err("invalid PDF range".into());
    }
    let mut body = Vec::with_capacity(length as usize);
    file.seek(SeekFrom::Start(offset))
        .map_err(|e| e.to_string())?;
    file.take(length)
        .read_to_end(&mut body)
        .map_err(|e| e.to_string())?;
    if body.len() as u64 != length {
        return Err("changed".into());
    }
    Ok(body)
}

#[tauri::command]
pub async fn asset_pdf_stat(
    app: tauri::AppHandle,
    webview: tauri::Webview,
    token: String,
) -> Result<PdfStat, String> {
    let owner = webview.label().to_owned();
    super::blocking(move || {
        granted_pdf(&app.state::<AssetGrants>(), &owner, &token).map(|(_, stat)| stat)
    })
    .await
}

/// One byte range of a granted PDF as a raw IPC body (no JSON array).
/// `size` and `mtime` are what `asset_pdf_stat` returned; a file changed
/// since fails with `changed` so the viewer reopens it.
#[tauri::command]
pub async fn asset_pdf_read(
    app: tauri::AppHandle,
    webview: tauri::Webview,
    token: String,
    offset: u64,
    length: u64,
    size: u64,
    mtime: u64,
) -> Result<tauri::ipc::Response, String> {
    let owner = webview.label().to_owned();
    super::blocking(move || {
        read_pdf_range(
            &app.state::<AssetGrants>(),
            &owner,
            &token,
            &PdfStat { size, mtime },
            offset,
            length,
        )
        .map(tauri::ipc::Response::new)
    })
    .await
}

pub fn serve<R: Runtime>(
    context: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let app = context.app_handle().clone();
    let owner = context.webview_label().to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        // A picture inserted in the document editor and not saved yet.
        let staged = request
            .uri()
            .query()
            .and_then(|q| q.split('&').find_map(|pair| pair.strip_prefix("staged=")))
            .map(str::to_owned);
        let result = match staged {
            Some(id) => crate::modules::docx::staged_image(
                &app.state::<crate::modules::docx::Staging>(),
                &owner,
                &id,
            )
            .map(|(body, mime)| response(200, mime, body))
            .ok_or_else(|| "unknown staged picture".to_string()),
            None => respond(&app.state::<AssetGrants>(), &owner, &request),
        };
        responder.respond(result.unwrap_or_else(|_| response(403, "text/plain", Vec::new())));
    });
}

fn response(status: u16, mime: &str, body: Vec<u8>) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header("Content-Type", mime)
        .header("X-Content-Type-Options", "nosniff")
        .header(
            "Content-Security-Policy",
            "sandbox; default-src 'none'; style-src 'unsafe-inline'",
        )
        .header("Cache-Control", "no-store")
        .header("Referrer-Policy", "no-referrer")
        .body(body)
        .expect("static asset response")
}

fn respond(
    grants: &AssetGrants,
    owner: &str,
    request: &Request<Vec<u8>>,
) -> Result<Response<Vec<u8>>, String> {
    if request.method() != "GET" && request.method() != "HEAD" {
        return Err("unsupported method".into());
    }
    let mut token = None;
    let mut part = None;
    for pair in request.uri().query().unwrap_or("").split('&') {
        match pair.split_once('=') {
            Some(("token", value)) => token = Some(value),
            Some(("part", value)) => part = Some(value),
            _ => {}
        }
    }
    let token = token.ok_or("missing grant")?;
    let grant = grants
        .0
        .lock()
        .unwrap()
        .grants
        .get(token)
        .filter(|grant| grant.owner == owner)
        .cloned()
        .ok_or("invalid grant")?;
    let path = percent_encoding::percent_decode_str(
        request
            .uri()
            .path()
            .strip_prefix('/')
            .ok_or("invalid path")?,
    )
    .decode_utf8()
    .map_err(|e| e.to_string())?;
    let path =
        std::fs::canonicalize(resolve_path(&path, &grant.workspace)).map_err(|e| e.to_string())?;
    if grant.directory {
        super::read_policy::readable(&path)?;
    }
    if !within(&path, &grant) {
        return Err("outside media grant".into());
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let mut file = options.open(&path).map_err(|e| e.to_string())?;
    let actual = opened_path(&file)?;
    if grant.directory {
        super::read_policy::readable(&actual)?;
    }
    if !within(&actual, &grant) {
        return Err("opened asset escaped its grant".into());
    }
    // An image inside a granted Word document: one part, read on demand.
    if !grant.directory && is_document_path(&actual) {
        let part = percent_encoding::percent_decode_str(part.ok_or("missing document part")?)
            .decode_utf8()
            .map_err(|e| e.to_string())?;
        drop(file);
        let (body, mime) = crate::modules::docx::read_media(&actual, &part)?;
        let length = body.len();
        let mut result = response(
            200,
            mime,
            if request.method() == "HEAD" {
                Vec::new()
            } else {
                body
            },
        );
        result
            .headers_mut()
            .insert("Content-Length", length.to_string().parse().unwrap());
        return Ok(result);
    }
    let mime = media_type(&actual).ok_or("script-capable documents are not media")?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("asset is not a regular file".into());
    }
    let size = meta.len();
    let range = request
        .headers()
        .get("Range")
        .map(|value| {
            let ranges =
                http_range::HttpRange::parse(value.to_str().map_err(|e| e.to_string())?, size)
                    .map_err(|_| "invalid media range".to_string())?;
            if ranges.len() != 1 {
                return Err("one media range is required".into());
            }
            Ok::<_, String>((ranges[0].start, ranges[0].length.min(1024 * 1024)))
        })
        .transpose()?;
    let (start, length) = range.unwrap_or((0, size));
    let mut body = Vec::new();
    if request.method() != "HEAD" {
        file.seek(SeekFrom::Start(start))
            .map_err(|e| e.to_string())?;
        file.take(length)
            .read_to_end(&mut body)
            .map_err(|e| e.to_string())?;
    }
    let mut result = response(if range.is_some() { 206 } else { 200 }, mime, body);
    result
        .headers_mut()
        .insert("Accept-Ranges", "bytes".parse().unwrap());
    result
        .headers_mut()
        .insert("Content-Length", length.to_string().parse().unwrap());
    if range.is_some() {
        result.headers_mut().insert(
            "Content-Range",
            format!("bytes {start}-{}/{size}", start + length - 1)
                .parse()
                .unwrap(),
        );
    }
    Ok(result)
}

fn within(path: &Path, grant: &Grant) -> bool {
    #[cfg(unix)]
    {
        path == grant.root || (grant.directory && path.starts_with(&grant.root))
    }
    #[cfg(windows)]
    {
        if path.to_str().is_none() || grant.root.to_str().is_none() {
            return false;
        }
        let path = super::to_canon(path);
        let root = super::to_canon(&grant.root);
        path == root || (grant.directory && Path::new(&path).starts_with(root))
    }
}

fn media_type(path: &Path) -> Option<&'static str> {
    Some(
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "avif" => "image/avif",
            "bmp" => "image/bmp",
            "ico" => "image/x-icon",
            "svg" => "image/svg+xml",
            "mp4" => "video/mp4",
            "webm" => "video/webm",
            "mov" => "video/quicktime",
            "ogg" => "video/ogg",
            "mp3" => "audio/mpeg",
            "wav" => "audio/wav",
            "flac" => "audio/flac",
            "aac" => "audio/aac",
            "m4a" => "audio/mp4",
            "pdf" => "application/pdf",
            _ => return None,
        },
    )
}

fn opened_path(file: &File) -> Result<PathBuf, String> {
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        use std::os::unix::ffi::OsStrExt;
        let mut buffer = [0u8; libc::PATH_MAX as usize];
        if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, buffer.as_mut_ptr()) } == -1 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let end = buffer
            .iter()
            .position(|&byte| byte == 0)
            .ok_or("invalid path")?;
        Ok(PathBuf::from(std::ffi::OsStr::from_bytes(&buffer[..end])))
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).map_err(|e| e.to_string())
    }
    #[cfg(windows)]
    {
        super::local_file::canonicalize(file).map(PathBuf::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(path: &Path, token: &str) -> Request<Vec<u8>> {
        let encoded = percent_encoding::utf8_percent_encode(
            &super::super::to_canon(path),
            percent_encoding::NON_ALPHANUMERIC,
        )
        .to_string();
        Request::builder()
            .uri(format!("https://asset.localhost/{encoded}?token={token}"))
            .body(Vec::new())
            .unwrap()
    }

    #[test]
    fn revocation_invalidates_queued_grants_but_allows_the_new_page() {
        let dir = tempfile::tempdir().unwrap();
        let grants = AssetGrants::default();
        let path = super::super::to_canon(dir.path());
        let queued = grants.generation("main");
        grants.revoke_owner("main");
        assert!(grants
            .grant("main".into(), &path, WorkspaceEnv::Local, queued)
            .is_err());
        assert!(grants.0.lock().unwrap().grants.is_empty());
        assert!(grants
            .grant(
                "main".into(),
                &path,
                WorkspaceEnv::Local,
                grants.generation("main")
            )
            .is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn byte_distinct_siblings_are_not_inside_a_media_grant() {
        use std::os::unix::ffi::OsStrExt;
        let grant = Grant {
            owner: "main".into(),
            root: PathBuf::from("/repo�"),
            directory: true,
            workspace: WorkspaceEnv::Local,
        };
        assert!(!within(
            Path::new(std::ffi::OsStr::from_bytes(b"/repo\xff/private.png")),
            &grant
        ));
        assert!(within(Path::new("/repo�/safe.png"), &grant));
    }

    #[test]
    fn automatic_images_cannot_read_protected_canonical_paths() {
        let dir = tempfile::tempdir().unwrap();
        let protected = dir.path().join(".git");
        std::fs::create_dir(&protected).unwrap();
        let image = protected.join("secret.svg");
        std::fs::write(&image, "SYNTHETIC_PRIVATE_MEDIA").unwrap();
        let grants = AssetGrants::default();
        let token = grants
            .grant(
                "main".into(),
                &super::super::to_canon(dir.path()),
                WorkspaceEnv::Local,
                0,
            )
            .unwrap();
        assert!(respond(&grants, "main", &request(&image, &token)).is_err());
        #[cfg(unix)]
        {
            let link = dir.path().join("innocent.svg");
            std::os::unix::fs::symlink(&image, &link).unwrap();
            assert!(respond(&grants, "main", &request(&link, &token)).is_err());
        }
        // Explicitly selected media retains the user's direct file grant.
        let direct = grants
            .grant(
                "main".into(),
                &super::super::to_canon(&image),
                WorkspaceEnv::Local,
                0,
            )
            .unwrap();
        assert!(respond(&grants, "main", &request(&image, &direct)).is_ok());
    }

    #[test]
    fn asset_documents_and_ungranted_files_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let image = dir.path().join("safe.png");
        let html = dir.path().join("demo.html");
        let secret = outside.path().join("private.png");
        for path in [&image, &html, &secret] {
            std::fs::write(path, "SYNTHETIC_FIXTURE").unwrap();
        }
        let grants = AssetGrants::default();
        let token = grants
            .grant(
                "main".into(),
                &super::super::to_canon(dir.path()),
                WorkspaceEnv::Local,
                0,
            )
            .unwrap();
        assert!(respond(&grants, "main", &request(&html, &token)).is_err());
        assert!(respond(&grants, "main", &request(&secret, &token)).is_err());
        assert!(respond(&grants, "main", &request(&image, "unknown")).is_err());
        assert!(respond(&grants, "other", &request(&image, &token)).is_err());
        let result = respond(&grants, "main", &request(&image, &token)).unwrap();
        assert_eq!(result.body(), b"SYNTHETIC_FIXTURE");
        assert_eq!(result.headers()["Content-Type"], "image/png");
        assert!(result.headers()["Content-Security-Policy"]
            .to_str()
            .unwrap()
            .contains("sandbox"));
        grants.revoke_owner("main");
        assert!(respond(&grants, "main", &request(&image, &token)).is_err());
    }

    #[test]
    fn pdf_ranges_need_a_file_grant_and_an_unchanged_file() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = dir.path().join("paper.pdf");
        let image = dir.path().join("figure.png");
        std::fs::write(&pdf, b"%PDF-1.7 SYNTHETIC").unwrap();
        std::fs::write(&image, b"SYNTHETIC").unwrap();
        let grants = AssetGrants::default();
        let grant = |path: &Path| {
            grants
                .grant(
                    "main".into(),
                    &super::super::to_canon(path),
                    WorkspaceEnv::Local,
                    0,
                )
                .unwrap()
        };
        let token = grant(&pdf);
        let (_, stat) = granted_pdf(&grants, "main", &token).unwrap();
        assert_eq!(stat.size, 18);
        let read = |token: &str, owner: &str, stat: &PdfStat, offset, length| {
            read_pdf_range(&grants, owner, token, stat, offset, length)
        };
        assert_eq!(read(&token, "main", &stat, 9, 9).unwrap(), b"SYNTHETIC");
        assert_eq!(read(&token, "main", &stat, 0, 0).unwrap(), b"");
        // Out of bounds, overflowing or oversized ranges are refused.
        assert!(read(&token, "main", &stat, 10, 9).is_err());
        assert!(read(&token, "main", &stat, u64::MAX, 2).is_err());
        assert!(read(&token, "main", &stat, 0, PDF_READ_MAX + 1).is_err());
        // Another webview, a directory grant or a non-PDF grant reads nothing.
        assert!(read(&token, "other", &stat, 0, 4).is_err());
        assert!(read(&grant(dir.path()), "main", &stat, 0, 4).is_err());
        assert!(read(&grant(&image), "main", &stat, 0, 4).is_err());
        // A file rewritten since the viewer opened it reports a change.
        std::fs::write(&pdf, b"%PDF-1.7 SYNTHETIC, LONGER").unwrap();
        assert_eq!(read(&token, "main", &stat, 0, 4).unwrap_err(), "changed");
        grants.revoke_owner("main");
        assert!(granted_pdf(&grants, "main", &token).is_err());
    }

    #[test]
    fn document_grants_serve_image_parts_only() {
        let dir = tempfile::tempdir().unwrap();
        let doc = dir.path().join("report.docx");
        std::fs::write(&doc, crate::modules::docx::tests::sample()).unwrap();
        let grants = AssetGrants::default();
        let token = grants
            .grant(
                "main".into(),
                &super::super::to_canon(&doc),
                WorkspaceEnv::Local,
                0,
            )
            .unwrap();
        let with_part = |part: &str| {
            let base = request(&doc, &token);
            let uri = format!("{}&part={part}", base.uri());
            Request::builder().uri(uri).body(Vec::new()).unwrap()
        };
        let result = respond(&grants, "main", &with_part("word%2Fmedia%2Fimage1.png")).unwrap();
        assert_eq!(result.body(), b"\x89PNG fake");
        assert_eq!(result.headers()["Content-Type"], "image/png");
        // The package itself and its XML parts are never served.
        assert!(respond(&grants, "main", &request(&doc, &token)).is_err());
        assert!(respond(&grants, "main", &with_part("word%2Fdocument.xml")).is_err());
        assert!(respond(&grants, "other", &with_part("word%2Fmedia%2Fimage1.png")).is_err());
        // A directory grant does not reach into documents below it.
        let dir_token = grants
            .grant(
                "main".into(),
                &super::super::to_canon(dir.path()),
                WorkspaceEnv::Local,
                0,
            )
            .unwrap();
        let base = request(&doc, &dir_token);
        let uri = format!("{}&part=word%2Fmedia%2Fimage1.png", base.uri());
        let inside = Request::builder().uri(uri).body(Vec::new()).unwrap();
        assert!(respond(&grants, "main", &inside).is_err());
    }

    #[test]
    fn media_ranges_and_script_disabled_svg_remain_available() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("graphic.svg");
        std::fs::write(&path, "<svg><script>test()</script></svg>").unwrap();
        let grants = AssetGrants::default();
        let token = grants
            .grant(
                "main".into(),
                &super::super::to_canon(&path),
                WorkspaceEnv::Local,
                0,
            )
            .unwrap();
        let mut request = request(&path, &token);
        request
            .headers_mut()
            .insert("Range", "bytes=0-4".parse().unwrap());
        let response = respond(&grants, "main", &request).unwrap();
        assert_eq!(response.status(), 206);
        assert_eq!(response.body(), b"<svg>");
        assert_eq!(
            response.headers()["Content-Security-Policy"],
            "sandbox; default-src 'none'; style-src 'unsafe-inline'"
        );
    }
}
