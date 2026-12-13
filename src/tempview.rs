//! Temporary view: open a folder or .zip and browse just its fonts, without
//! adding them to the index. Zip contents are read into memory; nothing is
//! extracted to disk.

use crate::fontmeta::{self, FaceMeta};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Separator between a zip path and the entry name in virtual paths.
pub const ZIP_SEP: &str = "::";
const MAX_ENTRY: u64 = 64 << 20;
const MAX_TOTAL: u64 = 1 << 30;

pub struct TempFont {
    /// Real path, or `<zip>::<entry>` for zip members.
    pub virt_path: PathBuf,
    pub file_name: String,
    pub data: Arc<Vec<u8>>,
    pub hash: String,
    pub metas: Vec<FaceMeta>,
}

pub struct TempSource {
    pub source: PathBuf,
    pub label: String,
    pub fonts: Vec<TempFont>,
    /// (name, reason) for files that could not be shown.
    pub problems: Vec<(String, String)>,
}

fn is_font_name(n: &str) -> bool {
    let l = n.to_lowercase();
    crate::scan::SUPPORTED.iter().any(|e| l.ends_with(&format!(".{e}")))
}

fn add(out: &mut TempSource, virt: PathBuf, file_name: String, data: Vec<u8>) {
    let metas = fontmeta::read_faces(&data);
    if metas.is_empty() {
        out.problems.push((file_name, "not a readable font".into()));
        return;
    }
    out.fonts.push(TempFont {
        hash: blake3::hash(&data).to_hex().to_string(),
        virt_path: virt,
        file_name,
        data: Arc::new(data),
        metas,
    });
}

pub fn load(path: &Path) -> Result<TempSource, String> {
    let is_zip = path.is_file()
        && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    let label = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let mut out = TempSource { source: path.to_path_buf(), label, fonts: Vec::new(), problems: Vec::new() };
    if is_zip {
        let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut z = zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|e| format!("not a readable zip: {e}"))?;
        let mut total = 0u64;
        for i in 0..z.len() {
            let Ok(mut e) = z.by_index(i) else { continue };
            if e.is_dir() {
                continue;
            }
            let name = e.name().map(|n| n.to_string()).unwrap_or_default();
            if name.starts_with("__MACOSX/") || !is_font_name(&name) {
                continue;
            }
            let short = name.rsplit('/').next().unwrap_or(&name).to_string();
            if e.size() > MAX_ENTRY || total + e.size() > MAX_TOTAL {
                out.problems.push((short, "too large".into()));
                continue;
            }
            let mut data = Vec::with_capacity(e.size() as usize);
            if e.read_to_end(&mut data).is_err() {
                out.problems.push((short, "could not decompress".into()));
                continue;
            }
            total += data.len() as u64;
            let virt = PathBuf::from(format!("{}{ZIP_SEP}{name}", path.display()));
            add(&mut out, virt, short, data);
        }
    } else if path.is_dir() {
        for e in walkdir::WalkDir::new(path).into_iter().flatten() {
            if !e.file_type().is_file() {
                continue;
            }
            let name = e.file_name().to_string_lossy().to_string();
            if !is_font_name(&name) {
                continue;
            }
            match std::fs::read(e.path()) {
                Ok(d) => add(&mut out, e.path().to_path_buf(), name, d),
                Err(err) => out.problems.push((name, err.to_string())),
            }
        }
    } else {
        return Err("choose a folder or a .zip file".into());
    }
    Ok(out)
}
