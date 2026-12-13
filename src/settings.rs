//! User settings persisted as JSON. Portable mode: if a file named
//! `portable` sits next to the executable, all data lives beside it.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sort {
    Family,
    Name,
    Index,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VisionSettings {
    /// "none", "ollama", "lmstudio", "openai"
    pub provider: String,
    pub ollama_url: String,
    pub lmstudio_url: String,
    /// Explicitly configured OpenAI-compatible endpoint (local by default).
    pub openai_url: String,
    pub model: String,
    /// Apply AI results automatically when model confidence >= threshold.
    pub auto_apply: bool,
    pub threshold: f32,
}

impl Default for VisionSettings {
    fn default() -> Self {
        Self {
            provider: "none".into(),
            ollama_url: "http://127.0.0.1:11434".into(),
            lmstudio_url: "http://127.0.0.1:1234".into(),
            openai_url: String::new(),
            model: String::new(),
            auto_apply: true,
            threshold: 0.75,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub preview_text: String,
    /// Preview texts to choose from (right-click the preview box); the first
    /// three are built in, the rest are your own.
    pub preview_texts: Vec<String>,
    /// Which of `preview_texts` is the default (used when the box is empty).
    pub default_preview: usize,
    /// 0 = auto-fit, otherwise 1..=8.
    pub columns: u8,
    pub preview_px: f32,
    /// "everything", "all" (design fonts), "system", "tag:<tag>", or a category id.
    pub category: String,
    pub sort: Sort,
    pub theme: Theme,
    pub folders: Vec<PathBuf>,
    pub include_installed: bool,
    pub show_separators: bool,
    /// Also list system fonts inside appearance categories.
    pub system_in_views: bool,
    pub vision: VisionSettings,
    /// Contrast of the font-name labels, 0 (invisible) ..= 100 (full).
    pub label_contrast: u8,
    /// Contrast of the font-family name and count on cards, 0 (invisible)
    /// ..= 100 (full), like `label_contrast`.
    pub family_contrast: u8,
    /// Faint ring around letters that cancels monitor sharpening halos, 0 ..= 100 %.
    #[serde(default)]
    pub edge_ring: u8,
    /// Draw with DirectX (wgpu) instead of OpenGL. Takes effect after a restart.
    #[serde(default)]
    pub directx: bool,
    /// Older name of the setting above (stored inverted); read once, then dropped.
    #[serde(skip_serializing)]
    pub family_transparency: Option<u8>,
    /// Font names hidden (eye button); `label_contrast` is kept for showing again.
    pub names_hidden: bool,
    /// Shortcut that toggles `names_hidden`, e.g. "Ctrl+Shift+Backslash".
    pub hide_names_shortcut: String,
    /// Main view: "list", "cards" or "categories".
    pub view: String,
    /// Typefaces shown on each card in the Categories view.
    pub category_card_count: u8,
    /// Shortcuts for Cards, List, Categories (same order as `VIEWS`).
    pub view_shortcuts: [String; 3],
    /// Width of the card outline in points (0 = no line).
    pub card_line_width: f32,
    /// Custom colours for the light theme; `None` = theme default.
    pub colors_light: Palette,
    /// Custom colours for the dark theme.
    pub colors_dark: Palette,
    /// Marked-for-install state per temporary source (folder or zip path).
    pub temp_marks: std::collections::HashMap<String, Vec<String>>,
    /// Folder or zip whose temporary view was open; reopened at start.
    pub temp_open: Option<String>,
    /// Settings schema version, for one-time migrations. A file without it
    /// is treated as version 0.
    #[serde(default)]
    pub version: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            preview_text: PREVIEW_TEXTS[0].into(),
            preview_texts: PREVIEW_TEXTS.iter().map(|t| t.to_string()).collect(),
            default_preview: 0,
            columns: 3,
            preview_px: 28.0,
            category: "everything".into(),
            sort: Sort::Family,
            theme: Theme::System,
            folders: Vec::new(),
            include_installed: true,
            show_separators: false,
            system_in_views: false,
            vision: VisionSettings::default(),
            label_contrast: DEFAULT_LABEL_CONTRAST,
            family_contrast: DEFAULT_FAMILY_CONTRAST,
            edge_ring: 0,
            directx: false,
            family_transparency: None,
            names_hidden: true,
            hide_names_shortcut: DEFAULT_HIDE_NAMES_SHORTCUT.into(),
            view: "cards".into(),
            category_card_count: 5,
            view_shortcuts: DEFAULT_VIEW_SHORTCUTS.map(String::from),
            card_line_width: 0.0,
            colors_light: Palette::default(),
            colors_dark: Palette::default(),
            temp_marks: Default::default(),
            temp_open: None,
            version: SETTINGS_VERSION,
        }
    }
}

/// Built-in preview texts: the classic pangram, Lorem ipsum, a short
/// pangram, and a check of capitals, figures and punctuation.
pub const PREVIEW_TEXTS: [&str; 4] = [
    "The quick brown fox jumps over the lazy dog.",
    "Lorem ipsum dolor sit amet, consectetur adipiscing elit.",
    "Sphinx of black quartz, judge my vow.",
    "AaBbCcDdEeFf\n0123456789",
];

/// Built-in texts of earlier versions, replaced by the list above.
const OLD_PREVIEW_TEXTS: [&str; 1] = ["ABC.abc!XYZ,xyz?0-1+2=3{4}5[6]7:8;9<>@#$%^&*()"];

/// Most line breaks allowed in the preview text (so at most 6 lines).
pub const MAX_BREAKS: usize = 5;

/// `text` with line breaks after the first `MAX_BREAKS` removed.
pub fn limit_breaks(text: &str) -> String {
    let mut n = 0;
    text.chars()
        .filter(|&c| {
            if c == '\n' {
                n += 1;
                n <= MAX_BREAKS
            } else {
                true
            }
        })
        .collect()
}

/// Digits added by the # button.
pub const DIGITS: &str = "0123456789";

impl Settings {
    /// The default preview text (falls back to the fox pangram).
    pub fn default_preview_text(&self) -> String {
        self.preview_texts
            .get(self.default_preview)
            .filter(|t| !t.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| PREVIEW_TEXTS[0].into())
    }
}

/// Default contrast of the family name on cards (faint).
pub const DEFAULT_FAMILY_CONTRAST: u8 = 10;

/// Default contrast of the font names under each specimen.
pub const DEFAULT_LABEL_CONTRAST: u8 = 10;

pub const SETTINGS_VERSION: u32 = 4;
pub const DEFAULT_HIDE_NAMES_SHORTCUT: &str = "Ctrl+Shift+Backslash";
pub const DEFAULT_VIEW_SHORTCUTS: [&str; 3] = ["Shift+1", "Shift+2", "Shift+3"];
pub const VIEWS: [(&str, &str); 3] = [("cards", "Cards"), ("list", "List"), ("categories", "Categories")];

/// Optional colour overrides (sRGB). `None` keeps the theme's own colour.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Palette {
    /// Background behind the specimens / cards.
    pub page_bg: Option<[u8; 3]>,
    /// Card background (Cards and Categories views).
    pub card_bg: Option<[u8; 3]>,
    /// Card outline colour.
    pub card_line: Option<[u8; 3]>,
    /// Toolbar background.
    pub toolbar_bg: Option<[u8; 3]>,
}

pub fn data_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("portable").exists() {
                return dir.join("TypoRust-data");
            }
        }
    }
    if let Ok(d) = std::env::var("TYPORUST_DATA") {
        return PathBuf::from(d);
    }
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("TypoRust")
}

impl Settings {
    pub fn path() -> PathBuf {
        data_dir().join("settings.json")
    }
    pub fn load() -> Self {
        let mut s: Settings = std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        s.migrate();
        s
    }

    /// One-time upgrades of older settings files.
    pub fn migrate(&mut self) {
        if self.version < 2 {
            // v2: the default view became "All fonts"; older files saved
            // "All design fonts" only because it was the default.
            if self.category == "all" {
                self.category = "everything".into();
            }
        }
        if self.version < 3 {
            // v3 defaults: 3 columns, font names at 12%. Only values that were
            // still the old defaults are changed.
            if self.columns == 4 {
                self.columns = 3;
            }
            if self.label_contrast == 45 || self.label_contrast == 0 {
                self.label_contrast = 12;
            }
        }
        for (i, sc) in self.view_shortcuts.iter_mut().enumerate() {
            if sc.trim().is_empty() {
                *sc = DEFAULT_VIEW_SHORTCUTS[i].into();
            }
        }
        if !VIEWS.iter().any(|(id, _)| *id == self.view) {
            self.view = "cards".into();
        }
        if !(0.0..=8.0).contains(&self.card_line_width) {
            self.card_line_width = 0.0;
        }
        self.category_card_count = self.category_card_count.clamp(1, 50);
        if let Some(t) = self.family_transparency.take() {
            self.family_contrast = 100 - t.min(100);
        }
        self.family_contrast = self.family_contrast.min(100);
        self.edge_ring = self.edge_ring.min(100);
        // Built-in preview texts always come first; your own follow. The
        // chosen default is kept by its text, so new built-ins don't move it.
        let def_text = self
            .preview_texts
            .get(self.default_preview)
            .map(|t| if OLD_PREVIEW_TEXTS.contains(&t.as_str()) { PREVIEW_TEXTS[3].to_string() } else { t.clone() });
        let own: Vec<String> = self
            .preview_texts
            .iter()
            .filter(|t| !t.trim().is_empty() && !PREVIEW_TEXTS.contains(&t.as_str()) && !OLD_PREVIEW_TEXTS.contains(&t.as_str()))
            .cloned()
            .collect();
        self.preview_texts = PREVIEW_TEXTS.iter().map(|t| t.to_string()).chain(own).collect();
        self.default_preview = def_text.and_then(|t| self.preview_texts.iter().position(|x| *x == t)).unwrap_or(0);
        self.preview_text = limit_breaks(&self.preview_text);
        if self.preview_text.trim().is_empty() {
            self.preview_text = self.default_preview_text();
        }
        if self.hide_names_shortcut.trim().is_empty() {
            self.hide_names_shortcut = DEFAULT_HIDE_NAMES_SHORTCUT.into();
        }
        self.version = SETTINGS_VERSION;
    }
    pub fn save(&self) -> std::io::Result<()> {
        let p = Self::path();
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(tmp, p)
    }
}
