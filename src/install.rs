//! Per-user font installation (no administrator rights).
//!
//! This is the only code in typorust that changes the system, and it runs
//! only when the user clicks "Install marked fonts" and confirms. It copies
//! font files into `%LOCALAPPDATA%\Microsoft\Windows\Fonts`, registers them
//! under `HKCU\Software\Microsoft\Windows NT\CurrentVersion\Fonts` (exactly
//! what Windows does for "Install for me"), loads them for the current
//! session and notifies running apps. Uninstall via Windows Settings → Fonts.
//! Source files are never modified, moved or deleted.

use std::path::{Path, PathBuf};

pub const USER_FONTS_KEY: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Fonts";

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Installed(PathBuf),
    /// An identical file is already in the user font folder.
    AlreadyInstalled(PathBuf),
}

/// One file to install.
pub struct InstallItem<'a> {
    /// Original file name (e.g. `Brinnan Bold.otf`).
    pub file_name: &'a str,
    /// Name used for the registry value (e.g. `Brinnan Bold`).
    pub display_name: &'a str,
    pub data: &'a [u8],
}

fn sanitize(name: &str) -> String {
    let n: String = name
        .chars()
        .map(|c| if r#"<>:"/\|?*"#.contains(c) || c.is_control() { '_' } else { c })
        .collect();
    n.trim().trim_matches('.').to_string()
}

/// Install one file into `dir`, registering it under HKCU `reg_key`.
/// `dir`/`reg_key` are parameters so tests can use a scratch location.
pub fn install_to(dir: &Path, reg_key: &str, item: &InstallItem, load_now: bool) -> Result<Outcome, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let mut name = sanitize(item.file_name);
    if name.is_empty() {
        name = "font.ttf".into();
    }
    let lower = name.to_lowercase();
    if !(lower.ends_with(".ttf") || lower.ends_with(".otf") || lower.ends_with(".ttc") || lower.ends_with(".otc")) {
        return Err(format!("{name}: only TTF/OTF/TTC/OTC can be installed"));
    }
    let hash = blake3::hash(item.data);
    let (stem, ext) = match name.rfind('.') {
        Some(i) => (name[..i].to_string(), name[i..].to_string()),
        None => (name.clone(), String::new()),
    };
    let mut target = dir.join(&name);
    let mut n = 1;
    while target.exists() {
        if std::fs::read(&target).map(|d| blake3::hash(&d) == hash).unwrap_or(false) {
            return Ok(Outcome::AlreadyInstalled(target));
        }
        n += 1;
        target = dir.join(format!("{stem}-{n}{ext}"));
    }
    std::fs::write(&target, item.data).map_err(|e| format!("cannot write {}: {e}", target.display()))?;
    let kind = if lower.ends_with(".otf") || lower.ends_with(".otc") { "OpenType" } else { "TrueType" };
    register(reg_key, &format!("{} ({kind})", item.display_name), &target)?;
    if load_now {
        load_for_session(&target);
    }
    Ok(Outcome::Installed(target))
}

/// Install into the real per-user font folder.
pub fn install_for_user(item: &InstallItem) -> Result<Outcome, String> {
    let dir = crate::scan::user_font_dir().ok_or("no per-user font folder")?;
    install_to(&dir, USER_FONTS_KEY, item, true)
}

#[cfg(windows)]
fn register(reg_key: &str, value_name: &str, path: &Path) -> Result<(), String> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};
    let (key, _) = winreg::RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey_with_flags(reg_key, KEY_SET_VALUE)
        .map_err(|e| format!("registry: {e}"))?;
    key.set_value(value_name, &path.to_string_lossy().to_string())
        .map_err(|e| format!("registry: {e}"))
}

#[cfg(not(windows))]
fn register(_: &str, _: &str, _: &Path) -> Result<(), String> {
    Err("installation is only supported on Windows".into())
}

#[cfg(windows)]
fn load_for_session(path: &Path) {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        windows_sys::Win32::Graphics::Gdi::AddFontResourceW(wide.as_ptr());
    }
}

#[cfg(not(windows))]
fn load_for_session(_: &Path) {}

/// Tell running applications the font list changed (call once after a batch).
pub fn notify_font_change() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_FONTCHANGE,
        };
        let mut res = 0usize;
        SendMessageTimeoutW(HWND_BROADCAST, WM_FONTCHANGE, 0, 0, SMTO_ABORTIFHUNG, 2000, &mut res);
    }
}
