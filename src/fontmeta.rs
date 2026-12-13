//! Read-only extraction of OpenType metadata and Unicode coverage for one face.
//!
//! Everything here is deterministic and derived from the font's own tables
//! (name, OS/2, post, cmap, fvar). Nothing is guessed from the file path.

use serde::{Deserialize, Serialize};
use swash::{tag_from_bytes, FontDataRef, FontRef, StringId};

/// Metadata for a single face (or a named instance of a variable face).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct FaceMeta {
    /// Index of the face inside a TTC/OTC collection (0 for single fonts).
    pub face_index: u32,
    /// Named-instance index for variable fonts; -1 means the default instance.
    pub instance: i32,
    pub family: String,
    pub subfamily: String,
    pub full_name: String,
    pub postscript: String,
    pub manufacturer: String,
    pub copyright: String,
    pub weight: u16,
    /// OpenType width class percentage (100 = normal).
    pub width: f32,
    pub italic: bool,
    pub is_variable: bool,
    pub glyph_count: u16,
    /// Number of mapped Unicode code points.
    pub cp_count: u32,
    /// Fraction of `A–Z a–z 0–9` that the cmap maps (0..1).
    pub latin_coverage: f32,
    /// Fraction of mapped code points that sit in Private Use Areas.
    pub pua_fraction: f32,
    /// The font declares a Windows "symbol" cmap (platform 3, encoding 0).
    pub symbol_cmap: bool,
    pub is_monospace: bool,
    /// OS/2 sFamilyClass (high byte class, low byte subclass); -1 if absent.
    pub family_class: i16,
    pub panose: [u8; 10],
    /// Dominant non-Latin script block names, most-populated first.
    pub scripts: Vec<String>,
    /// A short run of characters the font actually maps; used as a glyph
    /// sample when the preview text is not supported.
    pub sample: String,
    /// Normalised variation coordinates for named instances (empty otherwise).
    pub coords: Vec<i16>,
}

impl FaceMeta {
    pub fn display_name(&self) -> String {
        if self.full_name.is_empty() {
            format!("{} {}", self.family, self.subfamily).trim().to_string()
        } else {
            self.full_name.clone()
        }
    }
}

/// Number of faces in a font file/collection (0 if the data is not a font).
pub fn face_count(data: &[u8]) -> usize {
    FontDataRef::new(data).map(|d| d.len()).unwrap_or(0)
}

fn name(font: &FontRef, id: StringId) -> String {
    let strings = font.localized_strings();
    // Prefer English (US) then any decodable entry.
    if let Some(s) = strings.find_by_id(id, Some("en")) {
        let t: String = s.chars().collect();
        if !t.trim().is_empty() {
            return t.trim().to_string();
        }
    }
    for s in strings {
        if s.id() == id && s.is_decodable() {
            let t: String = s.chars().collect();
            if !t.trim().is_empty() {
                return t.trim().to_string();
            }
        }
    }
    String::new()
}

fn be_u16(b: &[u8], o: usize) -> Option<u16> {
    b.get(o..o + 2).map(|s| u16::from_be_bytes([s[0], s[1]]))
}
fn be_u32(b: &[u8], o: usize) -> Option<u32> {
    b.get(o..o + 4)
        .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

/// True if the cmap table has a (3,0) Windows Symbol subtable.
fn has_symbol_cmap(font: &FontRef) -> bool {
    let Some(cmap) = font.table(tag_from_bytes(b"cmap")) else {
        return false;
    };
    let n = be_u16(cmap, 2).unwrap_or(0) as usize;
    (0..n).any(|i| {
        let o = 4 + i * 8;
        be_u16(cmap, o) == Some(3) && be_u16(cmap, o + 2) == Some(0)
    })
}

/// Minimum mapped letters before a script counts as "covered".
const SCRIPT_MIN: u32 = 16;

/// Extract metadata for every face (and named instance) in a font file.
/// Returns an empty vector for data that is not a parseable OpenType font.
pub fn read_faces(data: &[u8]) -> Vec<FaceMeta> {
    let mut out = Vec::new();
    for idx in 0..face_count(data) {
        let Some(font) = FontRef::from_index(data, idx) else {
            continue;
        };
        let base = read_face(&font, idx as u32);
        let instances: Vec<_> = font.instances().collect();
        if base.is_variable && !instances.is_empty() {
            for inst in instances {
                let mut m = base.clone();
                m.instance = inst.index() as i32;
                let sub = inst
                    .name(Some("en"))
                    .or_else(|| inst.name(None))
                    .map(|s| s.chars().collect::<String>())
                    .unwrap_or_default();
                if !sub.trim().is_empty() {
                    m.subfamily = sub.trim().to_string();
                    m.full_name = format!("{} {}", m.family, m.subfamily);
                }
                m.coords = inst.normalized_coords().collect();
                // Read weight/width axes from the instance's user values.
                for (axis, v) in font.variations().zip(inst.values()) {
                    match &axis.tag().to_be_bytes() {
                        b"wght" => m.weight = v.round().clamp(1.0, 1000.0) as u16,
                        b"wdth" => m.width = v,
                        b"ital" => m.italic = m.italic || v >= 0.5,
                        _ => {}
                    }
                }
                out.push(m);
            }
        } else {
            out.push(base);
        }
    }
    out
}

fn read_face(font: &FontRef, face_index: u32) -> FaceMeta {
    let attrs = font.attributes();
    let typo_family = name(font, StringId::TypographicFamily);
    let typo_sub = name(font, StringId::TypographicSubFamily);
    let family = if typo_family.is_empty() {
        name(font, StringId::Family)
    } else {
        typo_family
    };
    let subfamily = if typo_sub.is_empty() {
        name(font, StringId::SubFamily)
    } else {
        typo_sub
    };
    let metrics = font.metrics(&[]);

    // Coverage, tallied by Unicode script property of mapped letters.
    use swash::text::{Codepoint, Script};
    let charmap = font.charmap();
    let gm = font.glyph_metrics(&[]);
    let mut cp_count = 0u32;
    let mut pua = 0u32;
    let mut per_script: std::collections::HashMap<&'static str, u32> = Default::default();
    // Spacing (non-combining, non-zero-advance) glyphs, for samples.
    let mut mapped: Vec<(u32, &'static str)> = Vec::new();
    charmap.enumerate(|cp, gid| {
        if gid == 0 {
            return;
        }
        cp_count += 1;
        if (0xE000..=0xF8FF).contains(&cp) || cp >= 0xF0000 {
            pua += 1;
        }
        let Some(c) = char::from_u32(cp) else { return };
        let sc = c.script();
        let name = if matches!(sc, Script::Common | Script::Inherited | Script::Unknown) {
            ""
        } else {
            sc.name()
        };
        if c.is_alphabetic() && !name.is_empty() && sc != Script::Latin {
            *per_script.entry(name).or_default() += 1;
        }
        if mapped.len() < 8192 && gm.advance_width(gid) > 0.0 && c.combining_class() == 0 {
            mapped.push((cp, name));
        }
    });
    let latin: Vec<char> = ('A'..='Z').chain('a'..='z').chain('0'..='9').collect();
    let latin_hits = latin.iter().filter(|c| charmap.map(**c) != 0).count();
    let latin_coverage = latin_hits as f32 / latin.len() as f32;

    let mut scripts: Vec<(u32, &str)> = per_script
        .into_iter()
        .filter(|(_, n)| *n >= SCRIPT_MIN)
        .map(|(name, n)| (n, name))
        .collect();
    scripts.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));

    let symbol_cmap = has_symbol_cmap(font);

    // OS/2 classification fields.
    let (family_class, panose) = match font.table(tag_from_bytes(b"OS/2")) {
        Some(os2) if os2.len() >= 42 => {
            let fc = be_u16(os2, 30).map(|v| v as i16).unwrap_or(-1);
            let mut p = [0u8; 10];
            p.copy_from_slice(&os2[32..42]);
            (fc, p)
        }
        _ => (-1, [0u8; 10]),
    };
    let post_fixed = font
        .table(tag_from_bytes(b"post"))
        .and_then(|p| be_u32(p, 12))
        .map(|v| v != 0)
        .unwrap_or(false);

    let sample = glyph_sample(&mapped, &scripts);

    FaceMeta {
        face_index,
        instance: -1,
        full_name: name(font, StringId::Full),
        postscript: name(font, StringId::PostScript),
        manufacturer: name(font, StringId::Manufacturer),
        copyright: name(font, StringId::Copyright),
        family,
        subfamily,
        weight: attrs.weight().0,
        width: attrs.stretch().to_percentage(),
        italic: !matches!(attrs.style(), swash::Style::Normal),
        is_variable: attrs.has_variations(),
        glyph_count: metrics.glyph_count,
        cp_count,
        latin_coverage,
        pua_fraction: if cp_count == 0 {
            0.0
        } else {
            pua as f32 / cp_count as f32
        },
        symbol_cmap,
        is_monospace: metrics.is_monospace || post_fixed,
        family_class,
        panose,
        scripts: scripts.into_iter().map(|(_, s)| s.to_string()).collect(),
        sample,
        coords: Vec::new(),
    }
}

/// Choose a short sample of characters that the font really maps.
/// Prefers letters of the dominant non-Latin script, then any printable
/// spacing glyphs.
fn glyph_sample(mapped: &[(u32, &str)], scripts: &[(u32, &str)]) -> String {
    let printable = |cp: u32| {
        char::from_u32(cp).is_some_and(|c| !c.is_control() && !c.is_whitespace())
    };
    let mut out = String::new();
    let push = |out: &mut String, it: &mut dyn Iterator<Item = u32>, alpha_only: bool| {
        for cp in it {
            if out.chars().count() >= 24 {
                return;
            }
            if printable(cp) {
                let c = char::from_u32(cp).unwrap();
                if (!alpha_only || c.is_alphabetic()) && !out.contains(c) {
                    out.push(c);
                }
            }
        }
    };
    if let Some((_, script)) = scripts.first() {
        let mut it = mapped.iter().filter(|(_, s)| s == script).map(|(cp, _)| *cp);
        push(&mut out, &mut it, true);
    }
    if out.chars().count() < 8 {
        out.clear();
        let mut it = mapped.iter().map(|(cp, _)| *cp).filter(|cp| *cp > 0x20);
        push(&mut out, &mut it, false);
    }
    out
}

/// Fraction of non-whitespace characters in `text` that the face maps.
pub fn text_coverage(font: &FontRef, text: &str) -> f32 {
    let cm = font.charmap();
    let mut total = 0;
    let mut hit = 0;
    for c in text.chars().filter(|c| !c.is_whitespace()) {
        total += 1;
        if cm.map(c) != 0 {
            hit += 1;
        }
    }
    if total == 0 {
        1.0
    } else {
        hit as f32 / total as f32
    }
}

/// Style words that some fonts put into the family name ("2Toon Italic",
/// "4114 Blaster Condensed") instead of the style name.
const STYLE_WORDS: &[&str] = &[
    "italic", "oblique", "slanted", "bold", "light", "thin", "hairline", "medium", "black", "heavy",
    "regular", "normal", "book", "roman", "plain", "semibold", "demibold", "extrabold", "ultrabold",
    "semilight", "extralight", "ultralight", "demi", "semi", "extra", "ultra", "condensed", "cond",
    "compressed", "narrow", "expanded", "extended", "wide", "shadow", "outline", "outlined", "inline",
    "3d", "rotalic", "leftalic", "super-italic", "superitalic", "laser", "gradient", "halftone",
    "engraved", "straight", "title", "punch", "staggered", "semi-italic", "semi-condensed",
    "semi-expanded", "extra-condensed", "extra-expanded", "ultra-condensed", "ultra-expanded",
    "bold-italic", "bolditalic", "lightitalic", "it", "bd", "lt", "md", "rg",
];

/// The name a typeface is grouped under: the family name with trailing style
/// words removed, so "4114 Blaster Italic" and "4114 Blaster Condensed" both
/// group as "4114 Blaster". Never returns an empty name.
pub fn group_name(family: &str) -> String {
    let mut words: Vec<&str> = family.split_whitespace().collect();
    while words.len() > 1 {
        let last = words[words.len() - 1].to_lowercase();
        let last = last.trim_matches(|c: char| c == '-' || c == '_' || c == '.' || c == ',');
        if last.is_empty() || STYLE_WORDS.contains(&last) {
            words.pop();
        } else {
            break;
        }
    }
    let s = words.join(" ");
    let s = s.trim_end_matches(|c: char| c == '-' || c == '_' || c == ',' || c == ' ').to_string();
    if s.is_empty() { family.trim().to_string() } else { s }
}

#[cfg(test)]
mod group_tests {
    use super::group_name;
    #[test]
    fn strips_style_words_from_family_names() {
        assert_eq!(group_name("4114 Blaster Italic"), "4114 Blaster");
        assert_eq!(group_name("4114 Blaster Condensed"), "4114 Blaster");
        assert_eq!(group_name("2Toon Expanded Italic"), "2Toon");
        assert_eq!(group_name("2Toon Shadow"), "2Toon");
        assert_eq!(group_name("2Toon2"), "2Toon2");
        assert_eq!(group_name("1st Cav II"), "1st Cav II");
        assert_eq!(group_name("Bold"), "Bold");
        assert_eq!(group_name("Segoe UI Black"), "Segoe UI");
        assert_eq!(group_name("Arial"), "Arial");
    }
}
