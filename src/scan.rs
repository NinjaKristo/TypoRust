//! Read-only discovery of font files (installed and in user folders).
//!
//! Nothing here installs, registers, moves or modifies fonts.

use crate::classify::{self, Origin};
use crate::db;
use crate::fontmeta;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

pub const SUPPORTED: &[&str] = &["ttf", "otf", "ttc", "otc"];
/// Font-ish formats we recognise but do not render in this release.
pub const UNSUPPORTED: &[&str] = &[
    "fon", "fnt", "pfb", "pfm", "afm", "woff", "woff2", "compositefont", "bdf", "pcf", "dfont",
    "suit", "eot",
];

#[derive(Debug, Clone)]
pub enum ScanMsg {
    Progress { done: usize, total: usize, current: String },
    Finished { files: usize, faces_new: usize, problems: usize, millis: u128 },
    Error(String),
}

/// Registry knowledge used as provenance evidence.
#[derive(Debug, Default, Clone)]
pub struct Registry {
    /// Lowercased file names / paths registered machine-wide (HKLM).
    pub machine: HashSet<String>,
    /// Lowercased full paths registered per-user (HKCU).
    pub user: HashSet<String>,
}

#[cfg(windows)]
pub fn read_registry() -> Registry {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;
    let key = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts";
    let mut reg = Registry::default();
    let read = |root: RegKey, into: &mut HashSet<String>| {
        if let Ok(k) = root.open_subkey(key) {
            for (_, v) in k.enum_values().flatten() {
                let s = v.to_string().trim_matches('"').to_lowercase();
                if !s.is_empty() {
                    // Store both the full value and its file name.
                    if let Some(name) = Path::new(&s).file_name() {
                        into.insert(name.to_string_lossy().to_string());
                    }
                    into.insert(s);
                }
            }
        }
    };
    read(RegKey::predef(HKEY_LOCAL_MACHINE), &mut reg.machine);
    read(RegKey::predef(HKEY_CURRENT_USER), &mut reg.user);
    reg
}

#[cfg(not(windows))]
pub fn read_registry() -> Registry {
    Registry::default()
}

pub fn system_font_dir() -> PathBuf {
    let win = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
    PathBuf::from(win).join("Fonts")
}

pub fn user_font_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("Microsoft").join("Windows").join("Fonts"))
}

/// Where a file was found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Source {
    SystemDir,
    UserDir,
    Folder,
}

impl Source {
    fn as_str(self) -> &'static str {
        match self {
            Source::SystemDir => "windows-fonts-dir",
            Source::UserDir => "user-fonts-dir",
            Source::Folder => "folder",
        }
    }
}

/// Decide a file's origin from location, registration and known identity.
/// Being installed does not make a font a Windows system font.
pub fn decide_origin(
    path: &Path,
    source: Source,
    reg: &Registry,
    faces: &[fontmeta::FaceMeta],
) -> (Origin, String) {
    let lower = path.to_string_lossy().to_lowercase();
    let fname = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match source {
        Source::SystemDir => {
            let registered = reg.machine.contains(&fname) || reg.machine.contains(&lower);
            let known = faces
                .iter()
                .any(|f| classify::is_known_windows_family(&f.family));
            let ms = faces.iter().any(|f| {
                f.manufacturer.to_lowercase().contains("microsoft")
                    || f.copyright.to_lowercase().contains("microsoft")
            });
            if registered && known && ms {
                (
                    Origin::System,
                    "in %WINDIR%\\Fonts, registered in HKLM, known Windows family, Microsoft name-table vendor/copyright".into(),
                )
            } else if registered && known {
                (
                    Origin::System,
                    "in %WINDIR%\\Fonts, registered in HKLM, known Windows family".into(),
                )
            } else if registered {
                (
                    Origin::Installed,
                    "in %WINDIR%\\Fonts and registered in HKLM, but not a known Windows family".into(),
                )
            } else {
                (
                    Origin::Unknown,
                    "in %WINDIR%\\Fonts but not registered; provenance uncertain".into(),
                )
            }
        }
        Source::UserDir => {
            let registered = reg.user.contains(&lower) || reg.user.contains(&fname);
            (
                Origin::Installed,
                if registered {
                    "per-user install (registered in HKCU)".into()
                } else {
                    "in per-user fonts folder (not registered in HKCU)".into()
                },
            )
        }
        Source::Folder => (Origin::External, "found in a user-selected folder".into()),
    }
}

fn ext_of(p: &Path) -> String {
    p.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn mtime(md: &std::fs::Metadata) -> i64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Collect candidate files from all sources.
pub fn collect(folders: &[PathBuf], include_installed: bool) -> Vec<(PathBuf, Source)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut walk = |root: &Path, src: Source, out: &mut Vec<(PathBuf, Source)>| {
        for e in walkdir::WalkDir::new(root)
            .follow_links(false)
            .into_iter()
            .flatten()
        {
            if !e.file_type().is_file() {
                continue;
            }
            let ext = ext_of(e.path());
            if SUPPORTED.contains(&ext.as_str()) || UNSUPPORTED.contains(&ext.as_str()) {
                let key = e.path().to_string_lossy().to_lowercase();
                if seen.insert(key) {
                    out.push((e.path().to_path_buf(), src));
                }
            }
        }
    };
    if include_installed {
        walk(&system_font_dir(), Source::SystemDir, &mut out);
        if let Some(u) = user_font_dir() {
            if u.exists() {
                walk(&u, Source::UserDir, &mut out);
            }
        }
    }
    for f in folders {
        if f.exists() {
            walk(f, Source::Folder, &mut out);
        }
    }
    out
}

/// Scan all sources and bring the index up to date. Unchanged files
/// (same path, size and mtime) are not re-read.
pub fn scan(
    db_path: &Path,
    folders: &[PathBuf],
    include_installed: bool,
    tx: Option<&Sender<ScanMsg>>,
    cancel: Arc<AtomicBool>,
) -> Result<(usize, usize, usize), String> {
    let t0 = std::time::Instant::now();
    let conn = db::open(db_path).map_err(|e| e.to_string())?;
    let reg = read_registry();
    let files = collect(folders, include_installed);
    let total = files.len();
    let mut keep = HashSet::new();
    let mut faces_new = 0;
    let mut problems = 0;
    conn.execute_batch("BEGIN").ok();
    for (i, (path, source)) in files.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let pstr = path.to_string_lossy().to_string();
        keep.insert(pstr.clone());
        if let Some(tx) = tx {
            if i % 16 == 0 {
                let _ = tx.send(ScanMsg::Progress { done: i, total, current: pstr.clone() });
            }
        }
        let Ok(md) = std::fs::metadata(path) else { continue };
        let (size, mt) = (md.len() as i64, mtime(&md));
        let ext = ext_of(path);
        if UNSUPPORTED.contains(&ext.as_str()) {
            problems += 1;
            let _ = db::upsert_file(
                &conn, &pstr, size, mt, "", Origin::Unknown, "", "unsupported",
                &format!(".{ext} format is not supported in this release"), source.as_str(),
            );
            continue;
        }
        if let Ok(Some(row)) = db::file_row(&conn, &pstr) {
            if row.size == size && row.mtime == mt && row.status == "ok" && !row.hash.is_empty() {
                // Origin may change if registry changed; cheap to refresh.
                if let Ok(true) = db::has_faces(&conn, &row.hash) {
                    continue;
                }
            }
        }
        let data = match std::fs::read(path) {
            Ok(d) => d,
            Err(e) => {
                problems += 1;
                let _ = db::upsert_file(&conn, &pstr, size, mt, "", Origin::Unknown, "", "error", &e.to_string(), source.as_str());
                continue;
            }
        };
        let hash = blake3::hash(&data).to_hex().to_string();
        let faces = fontmeta::read_faces(&data);
        if faces.is_empty() {
            problems += 1;
            let _ = db::upsert_file(&conn, &pstr, size, mt, &hash, Origin::Unknown, "", "invalid",
                "not a parseable OpenType/TrueType font", source.as_str());
            continue;
        }
        let (origin, evidence) = decide_origin(path, *source, &reg, &faces);
        if !db::has_faces(&conn, &hash).unwrap_or(false) {
            for f in &faces {
                if db::insert_face(&conn, &hash, f).is_ok() {
                    faces_new += 1;
                }
            }
        }
        let _ = db::upsert_file(&conn, &pstr, size, mt, &hash, origin, &evidence, "ok", "", source.as_str());
        if i % 200 == 199 {
            conn.execute_batch("COMMIT; BEGIN").ok();
        }
    }
    conn.execute_batch("COMMIT").ok();
    if !cancel.load(Ordering::Relaxed) {
        let _ = db::prune_files(&conn, &keep);
    }
    if let Some(tx) = tx {
        let _ = tx.send(ScanMsg::Finished {
            files: total,
            faces_new,
            problems,
            millis: t0.elapsed().as_millis(),
        });
    }
    Ok((total, faces_new, problems))
}
