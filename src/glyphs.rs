//! Glyph viewer data: which glyphs a typeface really contains, and drawing
//! one glyph into a fixed-size cell. Read-only; works on font bytes in memory.

use swash::scale::{Render, ScaleContext, Source, StrikeWith};
use swash::zeno::Format;
use swash::FontRef;

/// One glyph in the viewer: the character it is mapped to (if any) and its id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Glyph {
    pub ch: Option<char>,
    pub id: u16,
}

/// Designed glyphs of a typeface, split for the viewer.
#[derive(Debug, Default, Clone)]
pub struct GlyphSet {
    /// Characters used for English (Basic Latin, Latin-1, punctuation,
    /// currency, common symbols, f-ligatures).
    pub english: Vec<Glyph>,
    /// Every other mapped character (other languages, symbols, private use).
    pub other: Vec<Glyph>,
    /// Glyphs with no character of their own (alternates, ligatures, …).
    pub unmapped: Vec<Glyph>,
}

/// True for the characters shown in the default (English) glyph view.
pub fn is_english(c: char) -> bool {
    matches!(c as u32,
        0x21..=0x7E          // Basic Latin
        | 0xA1..=0xFF        // Latin-1 Supplement (é, ü, ©, £ …)
        | 0x2010..=0x2027    // dashes, quotes, bullets, ellipsis
        | 0x2030..=0x203A    // per mille, primes, angle quotes
        | 0x2044 | 0x20AC    // fraction slash, euro
        | 0x2122 | 0x2116    // trade mark, numero
        | 0x2190..=0x2193    // arrows
        | 0x2212             // minus
        | 0xFB00..=0xFB06    // ff fi fl ffi ffl
    )
}

/// Every glyph the typeface actually draws. Characters mapped to glyph 0,
/// to an empty glyph, or to a copy of the "missing" box are left out.
pub fn designed(data: &[u8], face_index: u32, coords: &[i16]) -> GlyphSet {
    let Some(font) = FontRef::from_index(data, face_index as usize) else { return GlyphSet::default() };
    let mut ctx = ScaleContext::new();
    let mut scaler = ctx.builder(font).size(64.0).hint(false).normalized_coords(coords.iter().copied()).build();
    let has_outlines = scaler.has_outlines();
    let notdef: Option<Vec<(f32, f32)>> = scaler
        .scale_outline(0)
        .map(|o| o.points().iter().map(|p| (p.x, p.y)).collect::<Vec<_>>())
        .filter(|p| !p.is_empty());
    // Some(true) = has ink, Some(false) = empty or a copy of the missing box.
    let mut ink = |id: u16| -> bool {
        if !has_outlines {
            return true; // bitmap or colour-only typeface: trust the character map
        }
        match scaler.scale_outline(id) {
            Some(o) => {
                if o.points().is_empty() {
                    return false;
                }
                match &notdef {
                    Some(n) => !(o.points().len() == n.len() && o.points().iter().zip(n).all(|(p, q)| (p.x, p.y) == *q)),
                    None => true,
                }
            }
            None => true,
        }
    };
    let mut mapped: Vec<(char, u16)> = Vec::new();
    font.charmap().enumerate(|cp, id| {
        if id != 0 {
            if let Some(c) = char::from_u32(cp) {
                if !c.is_control() && !c.is_whitespace() {
                    mapped.push((c, id));
                }
            }
        }
    });
    mapped.sort_by_key(|m| m.0);
    let mut used = vec![false; font.glyph_metrics(&[]).glyph_count() as usize + 1];
    let mut ink_cache: std::collections::HashMap<u16, bool> = Default::default();
    let mut set = GlyphSet::default();
    for (c, id) in mapped {
        if let Some(u) = used.get_mut(id as usize) {
            *u = true;
        }
        let has = *ink_cache.entry(id).or_insert_with(|| ink(id));
        if !has {
            continue;
        }
        let g = Glyph { ch: Some(c), id };
        if is_english(c) {
            set.english.push(g);
        } else {
            set.other.push(g);
        }
    }
    let count = font.glyph_metrics(&[]).glyph_count();
    for id in 1..count {
        if !used.get(id as usize).copied().unwrap_or(true) && ink(id) {
            set.unmapped.push(Glyph { ch: None, id });
        }
    }
    set
}

/// A glyph drawn centred in a square cell of `cell` pixels (alpha only).
pub struct GlyphImage {
    pub size: usize,
    pub alpha: Vec<u8>,
}

/// Draw glyph `id` centred in a `cell`×`cell` image; glyph size is about 60%
/// of the cell. Returns `None` if the glyph cannot be drawn.
pub fn draw(ctx: &mut ScaleContext, data: &[u8], face_index: u32, coords: &[i16], id: u16, cell: usize) -> Option<GlyphImage> {
    let font = FontRef::from_index(data, face_index as usize)?;
    let px = cell as f32 * 0.6;
    let mut scaler = ctx.builder(font).size(px).hint(false).normalized_coords(coords.iter().copied()).build();
    let sources = [
        Source::ColorOutline(0),
        Source::ColorBitmap(StrikeWith::BestFit),
        Source::Outline,
        Source::Bitmap(StrikeWith::BestFit),
    ];
    let mut render = Render::new(&sources);
    render.format(Format::Alpha);
    let img = render.render(&mut scaler, id)?;
    let m = font.metrics(coords).scale(px);
    let adv = font.glyph_metrics(coords).scale(px).advance_width(id);
    // Capital letters sit in the middle of the cell; descenders go below.
    let cap = if m.cap_height > px * 0.2 && m.cap_height < px * 1.2 { m.cap_height } else { px * 0.7 };
    let baseline = ((cell as f32 + cap) / 2.0).round() as i32;
    let left = ((cell as f32 - adv.max(img.placement.width as f32)) / 2.0).round() as i32;
    let ox = if adv > 0.0 { left + img.placement.left } else { (cell as i32 - img.placement.width as i32) / 2 };
    let oy = baseline - img.placement.top;
    let (w, h) = (img.placement.width as usize, img.placement.height as usize);
    let channels = if img.content == swash::scale::image::Content::Color { 4 } else { 1 };
    let mut alpha = vec![0u8; cell * cell];
    for y in 0..h {
        let ty = oy + y as i32;
        if ty < 0 || ty >= cell as i32 {
            continue;
        }
        for x in 0..w {
            let tx = ox + x as i32;
            if tx < 0 || tx >= cell as i32 {
                continue;
            }
            let i = (y * w + x) * channels + channels - 1;
            let a = img.data.get(i).copied().unwrap_or(0);
            let t = &mut alpha[ty as usize * cell + tx as usize];
            *t = (*t).max(a);
        }
    }
    Some(GlyphImage { size: cell, alpha })
}
