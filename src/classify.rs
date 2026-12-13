//! Category taxonomy and deterministic (no-AI) classification rules.
//!
//! Two independent concepts are kept apart:
//! * [`Origin`] — where a font comes from (Windows system, user-installed,
//!   external folder, unknown). Never decided by appearance.
//! * appearance category — the visual family (serif, script, …).

use crate::fontmeta::FaceMeta;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
pub enum Origin {
    /// Shipped with Windows (corroborated by location, registration and known identity).
    System,
    /// Installed by a user or application (machine-wide or per-user).
    Installed,
    /// Found in a user-selected folder; not installed.
    External,
    Unknown,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Origin::System => "system",
            Origin::Installed => "installed",
            Origin::External => "external",
            Origin::Unknown => "unknown",
        }
    }
    pub fn parse(s: &str) -> Origin {
        match s {
            "system" => Origin::System,
            "installed" => Origin::Installed,
            "external" => Origin::External,
            _ => Origin::Unknown,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Origin::System => "Windows system font",
            Origin::Installed => "Installed (user/application)",
            Origin::External => "External folder (not installed)",
            Origin::Unknown => "Unknown origin",
        }
    }
    /// Preference when the same file content appears in several places.
    pub fn rank(self) -> u8 {
        match self {
            Origin::System => 0,
            Origin::Installed => 1,
            Origin::External => 2,
            Origin::Unknown => 3,
        }
    }
}

/// Built-in category ids. User categories use any other id string.
pub const SERIF: &str = "serif";
pub const SANS: &str = "sans";
pub const MONO: &str = "mono";
pub const SCRIPT: &str = "script";
pub const DISPLAY: &str = "display";
pub const SYMBOLS: &str = "symbols";
pub const NONLATIN: &str = "nonlatin";
pub const REVIEW: &str = "review";
/// Former narrow categories, now expressed as a broad category plus a tag.
pub const SLAB: &str = "slab";
pub const HAND: &str = "hand";
pub const BLACKLETTER: &str = "blackletter";
pub const ROUNDED: &str = "rounded";

/// (id, default label, included in "All design fonts" by default)
pub const BUILTIN: &[(&str, &str, bool)] = &[
    (SERIF, "Serif", true),
    (SANS, "Sans Serif", true),
    (MONO, "Monospace", true),
    (SCRIPT, "Script & Handwritten", true),
    (DISPLAY, "Display & Decorative", true),
    (SYMBOLS, "Symbols / Icons / Dingbats", false),
    (NONLATIN, "Non-Latin / Specialist", true),
    (REVIEW, "Unclassified", false),
];

/// Legacy category -> (broad category, tag). Used to migrate old indexes
/// and to map model answers that use the old names.
pub const LEGACY: &[(&str, &str, &str)] = &[
    (SLAB, SERIF, "slab"),
    (ROUNDED, SANS, "rounded"),
    (HAND, SCRIPT, "handwritten"),
    (BLACKLETTER, DISPLAY, "blackletter"),
];

/// Broad visual categories a vision model may choose from. System,
/// symbols, non-Latin and monospace detection stay deterministic.
pub const VISUAL_TAXONOMY: &[&str] = &[SERIF, SANS, SCRIPT, DISPLAY, MONO];

/// Descriptive keywords. Searchable and selectable as views.
pub const STYLE_TAGS: &[&str] = &[
    "slab", "rounded", "handwritten", "calligraphic", "blackletter", "geometric", "humanist",
    "grotesque", "transitional", "didone", "condensed", "expanded", "high contrast", "monoline",
    "brush", "stencil", "distressed", "ornamental", "outline", "inline", "shadow", "pixel",
    "retro", "futuristic", "techno", "comic", "typewriter", "light", "bold", "italic",
];

/// Result of a classification step together with its provenance.
#[derive(Debug, Clone, PartialEq)]
pub struct RuleResult {
    pub category: String,
    pub tags: Vec<String>,
    pub source: &'static str,
    pub reason: String,
}

/// Is this face a symbol / icon / dingbat font? Uses cmap and declared
/// metadata evidence only, never the name.
///
/// A Windows symbol cmap (3,0) alone is not enough: legacy text fonts (for
/// example AutoCAD's EuroRoman/Technic) use it too. Those map all of A–Z and
/// do not declare themselves symbolic, so they are not treated as symbols.
pub fn is_symbol_font(m: &FaceMeta) -> bool {
    if m.cp_count == 0 {
        return false;
    }
    let declared = m.panose[0] == 5 || (m.family_class >> 8) == 12;
    if m.symbol_cmap {
        return declared || m.latin_coverage < 0.9;
    }
    // Mostly private-use glyphs (icon fonts).
    if m.pua_fraction > 0.5 {
        return true;
    }
    // No letters in any script, but has glyphs: dingbats, math pieces, braille.
    m.latin_coverage < 0.2 && m.scripts.is_empty()
}

/// Does the face primarily serve a non-Latin script?
pub fn is_non_latin(m: &FaceMeta) -> bool {
    m.latin_coverage < 0.5 && !m.scripts.is_empty()
}

/// Deterministic, metadata-only classification. Always available.
pub fn rule_classify(m: &FaceMeta) -> RuleResult {
    let r = |c: &str, why: String| {
        // Narrow legacy ids become broad category + tag.
        let (cat, tags) = match LEGACY.iter().find(|(old, _, _)| *old == c) {
            Some((_, broad, tag)) => (broad.to_string(), vec![tag.to_string()]),
            None => (c.to_string(), Vec::new()),
        };
        RuleResult { category: cat, tags, source: "rules", reason: why }
    };
    if m.cp_count == 0 {
        return r(REVIEW, "no Unicode mappings".into());
    }
    if is_symbol_font(m) {
        return r(
            SYMBOLS,
            format!(
                "cmap evidence: symbol cmap={}, PUA {:.0}%, Latin {:.0}%",
                m.symbol_cmap,
                m.pua_fraction * 100.0,
                m.latin_coverage * 100.0
            ),
        );
    }
    if is_non_latin(m) {
        return r(
            NONLATIN,
            format!(
                "Latin coverage {:.0}%, covers {}",
                m.latin_coverage * 100.0,
                m.scripts.join(", ")
            ),
        );
    }
    if m.is_monospace {
        return r(MONO, "fixed pitch (post/hmtx)".into());
    }
    // PANOSE family kind (byte 0): 2 = Latin Text, 3 = Hand Written,
    // 4 = Decorative, 5 = Symbol. Serif style is byte 1 for Latin Text.
    let p = m.panose;
    match p[0] {
        3 => return r(SCRIPT, "PANOSE family kind: Latin Hand Written".into()),
        4 => return r(DISPLAY, "PANOSE family kind: Latin Decorative".into()),
        2 => {
            // PANOSE serif style: 2..=5 cove/square-cove, 6 square (slab),
            // 7..=10 thin/bone/exaggerated/triangle, 11..=13 sans,
            // 14 flared, 15 rounded.
            match p[1] {
                6 => return r(SLAB, "PANOSE serif style 6 (square)".into()),
                2..=5 | 7..=10 => return r(SERIF, format!("PANOSE serif style {}", p[1])),
                11..=14 => return r(SANS, format!("PANOSE serif style {} (sans)", p[1])),
                15 => return r(ROUNDED, "PANOSE serif style 15 (rounded)".into()),
                _ => {}
            }
        }
        _ => {}
    }
    // IBM family class (OS/2 sFamilyClass high byte).
    if m.family_class >= 0 {
        let class = (m.family_class >> 8) & 0xFF;
        let sub = m.family_class & 0xFF;
        let _ = sub;
        match class {
            1..=4 | 7 => return r(SERIF, format!("OS/2 family class {class}")),
            5 => return r(SLAB, "OS/2 family class 5 (slab serif)".into()),
            8 => return r(SANS, "OS/2 family class 8 (sans serif)".into()),
            9 => return r(DISPLAY, "OS/2 family class 9 (ornamental)".into()),
            10 => return r(SCRIPT, "OS/2 family class 10 (script)".into()),
            12 => return r(SYMBOLS, "OS/2 family class 12 (symbolic)".into()),
            _ => {}
        }
    }
    r(REVIEW, "no conclusive metadata".into())
}

/// Categories decided from hard metadata evidence (cmap coverage, fixed
/// pitch). A vision model never overrides these.
pub fn is_deterministic(rule_cat: &str) -> bool {
    rule_cat == SYMBOLS || rule_cat == NONLATIN || rule_cat == MONO
}

/// Validated vision-model output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisionVerdict {
    pub primary_category: String,
    #[serde(default)]
    pub style_tags: Vec<String>,
    pub confidence: f32,
    #[serde(default)]
    pub reason: String,
    /// Free-text visual observations the model writes before deciding.
    #[serde(default, skip_serializing)]
    pub observations: String,
}

/// Validate a model's raw text against the schema and taxonomy.
/// Returns `Err` with a short description for invalid output.
pub fn validate_verdict(raw: &str) -> Result<VisionVerdict, String> {
    let json = extract_json_object(raw).ok_or("no JSON object in response")?;
    let v: VisionVerdict =
        serde_json::from_str(json).map_err(|e| format!("schema mismatch: {e}"))?;
    let (cat, implied) = normalize_category(&v.primary_category)
        .ok_or_else(|| format!("category '{}' not in taxonomy", v.primary_category))?;
    if !(0.0..=1.0).contains(&v.confidence) || v.confidence.is_nan() {
        return Err(format!("confidence {} out of range", v.confidence));
    }
    let mut tags: Vec<String> = v
        .style_tags
        .iter()
        .map(|t| t.trim().to_lowercase())
        .filter(|t| STYLE_TAGS.contains(&t.as_str()))
        .collect();
    if let Some(t) = implied {
        tags.insert(0, t.to_string());
    }
    tags.dedup();
    Ok(VisionVerdict {
        primary_category: cat.to_string(),
        style_tags: tags,
        confidence: v.confidence,
        reason: if v.reason.is_empty() { &v.observations } else { &v.reason }
            .chars()
            .take(300)
            .collect(),
        observations: String::new(),
    })
}

/// Map a model's category label onto a broad category id, plus the tag a
/// former narrow category implies (e.g. "slab serif" -> serif + "slab").
pub fn normalize_category(s: &str) -> Option<(&'static str, Option<&'static str>)> {
    let k: String = s
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    Some(match k.as_str() {
        "serif" => (SERIF, None),
        "sans" | "sansserif" => (SANS, None),
        "slab" | "slabserif" => (SERIF, Some("slab")),
        "mono" | "monospace" | "monospaced" => (MONO, None),
        "script" | "cursive" | "scriptcursive" | "scripthandwritten" => (SCRIPT, None),
        "hand" | "handwritten" | "handwriting" => (SCRIPT, Some("handwritten")),
        "display" | "decorative" | "displaydecorative" => (DISPLAY, None),
        "blackletter" | "gothic" | "blacklettergothic" => (DISPLAY, Some("blackletter")),
        "rounded" => (SANS, Some("rounded")),
        _ => return None,
    })
}

/// Find the first balanced top-level `{...}` object in text (models often
/// wrap JSON in prose or code fences).
pub fn extract_json_object(s: &str) -> Option<&str> {
    let start = s.find('{')?;
    let mut depth = 0i32;
    let mut in_str = false;
    let mut esc = false;
    for (i, c) in s[start..].char_indices() {
        if in_str {
            match (esc, c) {
                (true, _) => esc = false,
                (false, '\\') => esc = true,
                (false, '"') => in_str = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&s[start..start + i + 1]);
                }
            }
            _ => {}
        }
    }
    None
}

/// Known font family names that ship with Windows 10/11 (including
/// optional Features-on-Demand). Used only as *corroborating* evidence
/// together with location and registry registration.
pub const KNOWN_WINDOWS_FAMILIES: &[&str] = &[
    "Arial", "Arial Black", "Bahnschrift", "Calibri", "Cambria", "Cambria Math", "Candara",
    "Cascadia Code", "Cascadia Mono", "Comic Sans MS", "Consolas", "Constantia", "Corbel",
    "Courier New", "Ebrima", "Franklin Gothic", "Franklin Gothic Medium", "Gabriola", "Gadugi",
    "Georgia", "HoloLens MDL2 Assets", "Impact", "Ink Free", "Javanese Text", "Leelawadee UI",
    "Leelawadee", "Lucida Console", "Lucida Sans Unicode", "Malgun Gothic", "Marlett",
    "Microsoft Himalaya", "Microsoft JhengHei", "Microsoft JhengHei UI", "Microsoft New Tai Lue",
    "Microsoft PhagsPa", "Microsoft Sans Serif", "Microsoft Tai Le", "Microsoft YaHei",
    "Microsoft YaHei UI", "Microsoft Yi Baiti", "MingLiU-ExtB", "PMingLiU-ExtB",
    "MingLiU_HKSCS-ExtB", "Mongolian Baiti", "MS Gothic", "MS PGothic", "MS UI Gothic",
    "MV Boli", "Myanmar Text", "Nirmala UI", "Nirmala Text", "Palatino Linotype", "Segoe Fluent Icons",
    "Segoe MDL2 Assets", "Segoe Print", "Segoe Script", "Segoe UI", "Segoe UI Emoji",
    "Segoe UI Historic", "Segoe UI Symbol", "Segoe UI Variable", "Segoe UI Variable Display",
    "Segoe UI Variable Small", "Segoe UI Variable Text", "SimSun", "NSimSun", "SimSun-ExtB",
    "SimSun-ExtG", "Sitka", "Sitka Text", "Sitka Small", "Sitka Subheading", "Sitka Heading",
    "Sitka Display", "Sitka Banner", "Sylfaen", "Symbol", "Tahoma", "Times New Roman",
    "Trebuchet MS", "Verdana", "Webdings", "Wingdings", "Yu Gothic", "Yu Gothic UI",
    "Segoe UI Black", "Segoe UI Light", "Segoe UI Semibold", "Segoe UI Semilight",
    "Calibri Light", "Corbel Light", "Candara Light", "Yu Mincho", "Meiryo", "Meiryo UI",
    "MS Mincho", "MS PMincho", "Batang", "BatangChe", "Gulim", "GulimChe", "Dotum", "DotumChe",
    "Gungsuh", "GungsuhChe", "KaiTi", "FangSong", "SimHei", "DengXian", "DengXian Light",
    "Microsoft Uighur", "Aldhabi", "Andalus", "Arabic Typesetting", "Simplified Arabic",
    "Simplified Arabic Fixed", "Traditional Arabic", "Sakkal Majalla", "Urdu Typesetting",
    "Aparajita", "Kokila", "Utsaah", "Mangal", "Raavi", "Shruti", "Tunga", "Latha", "Gautami",
    "Kartika", "Vrinda", "Iskoola Pota", "Kalinga", "Shonar Bangla", "Vani", "Vijaya",
    "DokChampa", "Lao UI", "DaunPenh", "Khmer UI", "MoolBoran", "Estrangelo Edessa",
    "Euphemia", "Plantagenet Cherokee", "Nyala", "Gisha", "Levenim MT", "Miriam", "Miriam Fixed",
    "David", "FrankRuehl", "Narkisim", "Rod", "Aharoni", "Angsana New", "AngsanaUPC",
    "Browallia New", "BrowalliaUPC", "Cordia New", "CordiaUPC", "DilleniaUPC", "EucrosiaUPC",
    "FreesiaUPC", "IrisUPC", "JasmineUPC", "KodchiangUPC", "LilyUPC", "Leelawadee",
    "Segoe UI Variable Static",
];

/// Is `family` a known Windows-shipped family (case-insensitive)?
pub fn is_known_windows_family(family: &str) -> bool {
    let f = family.trim();
    KNOWN_WINDOWS_FAMILIES
        .iter()
        .any(|k| k.eq_ignore_ascii_case(f))
}
