//! Rasterization of specimens with the actual face, never a fallback.
//!
//! Text is shaped and scaled by `swash` straight from the font file's bytes,
//! so fonts never need to be installed or registered with the OS or with the
//! UI toolkit. Characters the face does not map are recorded as "missing"
//! rectangles so the UI can mark them visibly instead of substituting.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use swash::scale::{image::Content, Render, ScaleContext, Source, StrikeWith};
use swash::shape::{Direction, ShapeContext};
use swash::text::{Codepoint, Script};
use swash::zeno::Format;
use swash::FontRef;

/// Byte-budgeted LRU cache of font file contents.
pub struct FontStore {
    /// In-memory fonts (temporary view, zip members); never evicted.
    pinned: HashMap<PathBuf, Arc<Vec<u8>>>,
    files: HashMap<PathBuf, Arc<Vec<u8>>>,
    order: VecDeque<PathBuf>,
    bytes: usize,
    budget: usize,
}

impl FontStore {
    pub fn new(budget: usize) -> Self {
        Self { pinned: HashMap::new(), files: HashMap::new(), order: VecDeque::new(), bytes: 0, budget }
    }

    pub fn pin(&mut self, path: PathBuf, data: Arc<Vec<u8>>) {
        self.pinned.insert(path, data);
    }

    pub fn unpin_all(&mut self) {
        self.pinned.clear();
    }

    pub fn get(&mut self, path: &Path) -> Option<Arc<Vec<u8>>> {
        if let Some(d) = self.pinned.get(path) {
            return Some(d.clone());
        }
        if let Some(d) = self.files.get(path) {
            let d = d.clone();
            if let Some(pos) = self.order.iter().position(|p| p == path) {
                let p = self.order.remove(pos).unwrap();
                self.order.push_back(p);
            }
            return Some(d);
        }
        let data = Arc::new(std::fs::read(path).ok()?);
        self.bytes += data.len();
        self.files.insert(path.to_path_buf(), data.clone());
        self.order.push_back(path.to_path_buf());
        while self.bytes > self.budget && self.order.len() > 1 {
            if let Some(old) = self.order.pop_front() {
                if let Some(d) = self.files.remove(&old) {
                    self.bytes -= d.len();
                }
            }
        }
        Some(data)
    }
}

/// A rendered single line of text.
#[derive(Debug, Clone, Default)]
pub struct LineImage {
    pub width: usize,
    pub height: usize,
    /// Straight (unpremultiplied) RGBA. Outline glyphs are white with alpha
    /// so the UI can tint them; colour glyphs keep their colours.
    pub rgba: Vec<u8>,
    /// Pixel rectangles `[x, y, w, h]` where the face has no glyph.
    pub missing: Vec<[f32; 4]>,
    /// Fraction of the requested characters that the face maps.
    pub coverage: f32,
    /// True if the face's own glyph sample was shown instead of the text.
    pub used_sample: bool,
    /// The text that was actually drawn.
    pub drawn: String,
    /// True if the line was cut at `max_width`.
    pub clipped: bool,
}

pub struct Renderer {
    shape: ShapeContext,
    scale: ScaleContext,
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new()
    }
}

/// Options for one specimen line.
pub struct LineSpec<'a> {
    pub text: &'a str,
    /// Characters guaranteed to exist in the face; drawn instead of `text`
    /// when most of `text` is unsupported (symbol / non-Latin faces).
    pub sample: &'a str,
    pub px: f32,
    pub max_width: usize,
    pub coords: &'a [i16],
}

impl Renderer {
    pub fn new() -> Self {
        Self { shape: ShapeContext::new(), scale: ScaleContext::new() }
    }

    /// Render one line in face `face_index` of `data`.
    pub fn line(&mut self, data: &[u8], face_index: u32, spec: &LineSpec) -> Option<LineImage> {
        // Line breaks: draw the first line and the rest, and stack them.
        if let Some((top, bottom)) = spec.text.split_once('\n') {
            let a = self.line(data, face_index, &LineSpec { text: top, ..*spec })?;
            let b = self.line(data, face_index, &LineSpec { text: bottom, ..*spec })?;
            let width = a.width.max(b.width);
            let mut img = LineImage {
                width,
                height: a.height + b.height,
                rgba: vec![0u8; width * (a.height + b.height) * 4],
                missing: a.missing.clone(),
                coverage: (a.coverage + b.coverage) / 2.0,
                used_sample: a.used_sample || b.used_sample,
                drawn: format!("{}\n{}", a.drawn, b.drawn),
                clipped: a.clipped || b.clipped,
            };
            for (part, y0) in [(&a, 0), (&b, a.height)] {
                for y in 0..part.height {
                    let src = &part.rgba[y * part.width * 4..(y + 1) * part.width * 4];
                    let d = ((y0 + y) * width) * 4;
                    img.rgba[d..d + src.len()].copy_from_slice(src);
                }
            }
            img.missing.extend(b.missing.iter().map(|m| [m[0], m[1] + a.height as f32, m[2], m[3]]));
            return Some(img);
        }
        let font = FontRef::from_index(data, face_index as usize)?;
        let coverage = crate::fontmeta::text_coverage(&font, spec.text);
        let (text, used_sample) = if coverage < 0.5 && !spec.sample.is_empty() {
            (spec.sample, true)
        } else {
            (spec.text, false)
        };
        let px = spec.px.max(2.0);
        let height = (px * 1.45).ceil() as usize;
        let m = font.metrics(spec.coords).scale(px);
        let baseline = m.ascent.clamp(px * 0.8, px * 1.1).round();

        // Shape.
        struct G {
            id: u16,
            x: f32,
            y: f32,
            adv: f32,
        }
        let mut glyphs: Vec<G> = Vec::new();
        let mut pen = 0.0f32;
        for (run, script, rtl) in script_runs(text, para_rtl(text)) {
            let mut shaper = self
                .shape
                .builder(font)
                .script(script)
                .direction(if rtl { Direction::RightToLeft } else { Direction::LeftToRight })
                .size(px)
                .normalized_coords(spec.coords.iter().copied())
                .build();
            shaper.add_str(&run);
            shaper.shape_with(|cluster| {
                for g in cluster.glyphs {
                    glyphs.push(G { id: g.id, x: pen + g.x, y: g.y, adv: g.advance });
                    pen += g.advance;
                }
            });
        }
        let total_w = pen.ceil().max(1.0) as usize + 2;
        let width = total_w.min(spec.max_width.max(1));
        let mut img = LineImage {
            width,
            height,
            rgba: vec![0u8; width * height * 4],
            missing: Vec::new(),
            coverage,
            used_sample,
            drawn: text.to_string(),
            clipped: total_w > width,
        };

        let mut scaler = self
            .scale
            .builder(font)
            .size(px)
            .hint(false)
            .normalized_coords(spec.coords.iter().copied())
            .build();
        let sources = [
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
            Source::Bitmap(StrikeWith::BestFit),
        ];
        let mut render = Render::new(&sources);
        render.format(Format::Alpha);
        for g in &glyphs {
            if g.x >= width as f32 {
                break;
            }
            if g.id == 0 {
                let w = g.adv.max(px * 0.5);
                img.missing.push([g.x + 1.0, baseline - px * 0.68, (w - 2.0).max(2.0), px * 0.68]);
                continue;
            }
            let fx = g.x.fract();
            render.offset(swash::zeno::Vector::new(fx, 0.0));
            let Some(gi) = render.render(&mut scaler, g.id) else { continue };
            let ox = g.x.floor() as i32 + gi.placement.left;
            let oy = (baseline - g.y).round() as i32 - gi.placement.top;
            blit(&mut img, &gi.data, gi.content, gi.placement.width as usize, gi.placement.height as usize, ox, oy);
        }
        Some(img)
    }
}

fn blit(img: &mut LineImage, data: &[u8], content: Content, w: usize, h: usize, ox: i32, oy: i32) {
    for y in 0..h {
        let ty = oy + y as i32;
        if ty < 0 || ty >= img.height as i32 {
            continue;
        }
        for x in 0..w {
            let tx = ox + x as i32;
            if tx < 0 || tx >= img.width as i32 {
                continue;
            }
            let di = (ty as usize * img.width + tx as usize) * 4;
            match content {
                Content::Mask => {
                    let a = data[y * w + x];
                    if a == 0 {
                        continue;
                    }
                    // White ink; combine alpha with "over".
                    let da = img.rgba[di + 3] as u32;
                    let na = a as u32 + da * (255 - a as u32) / 255;
                    let mix = |dst: u8| -> u8 {
                        if na == 0 {
                            return 0;
                        }
                        ((255 * a as u32 + dst as u32 * da * (255 - a as u32) / 255) / na) as u8
                    };
                    img.rgba[di] = mix(img.rgba[di]);
                    img.rgba[di + 1] = mix(img.rgba[di + 1]);
                    img.rgba[di + 2] = mix(img.rgba[di + 2]);
                    img.rgba[di + 3] = na.min(255) as u8;
                }
                Content::Color | Content::SubpixelMask => {
                    let si = (y * w + x) * 4;
                    let (r, g, b, a) = (data[si], data[si + 1], data[si + 2], data[si + 3]);
                    if a == 0 {
                        continue;
                    }
                    // swash colour output is premultiplied.
                    let da = img.rgba[di + 3] as u32;
                    let inv = 255 - a as u32;
                    let na = a as u32 + da * inv / 255;
                    for (c, s) in [(0usize, r), (1, g), (2, b)] {
                        let dst_p = img.rgba[di + c] as u32 * da / 255;
                        let out_p = s as u32 + dst_p * inv / 255;
                        img.rgba[di + c] = if na == 0 { 0 } else { (out_p * 255 / na).min(255) as u8 };
                    }
                    img.rgba[di + 3] = na.min(255) as u8;
                }
            }
        }
    }
}

/// Standardised classification specimen: black glyphs on white, no names.
/// Returns PNG bytes.
/// Width of `text` in em units (width at 1 px), the widest line if it has a
/// line break. Fast: glyph advances only, no shaping.
pub fn text_em_width(data: &[u8], face_index: u32, coords: &[i16], text: &str) -> Option<f32> {
    let font = FontRef::from_index(data, face_index as usize)?;
    let cm = font.charmap();
    let gm = font.glyph_metrics(coords).scale(1.0);
    text.split('\n')
        .map(|l| l.chars().map(|c| gm.advance_width(cm.map(c))).sum::<f32>())
        .fold(None, |m: Option<f32>, w| Some(m.map_or(w, |m| m.max(w))))
        .filter(|w| *w > 0.0)
}

pub fn specimen_png(data: &[u8], face_index: u32, coords: &[i16], sample: &str, latin_ok: bool) -> Option<Vec<u8>> {
    const LINES_LATIN: [&str; 3] = ["Aa Bb Gg Qq Rr", "Hamburgefonstiv", "0123456789 & @"];
    let lines: Vec<String> = if latin_ok {
        LINES_LATIN.iter().map(|s| s.to_string()).collect()
    } else {
        let chars: Vec<char> = sample.chars().collect();
        chars.chunks(12).take(3).map(|c| c.iter().collect()).collect()
    };
    let mut r = Renderer::new();
    let px = 64.0;
    let pad = 24usize;
    let mut rendered = Vec::new();
    for l in &lines {
        let li = r.line(data, face_index, &LineSpec { text: l, sample: "", px, max_width: 1400, coords })?;
        rendered.push(li);
    }
    let w = rendered.iter().map(|l| l.width).max().unwrap_or(1) + pad * 2;
    let h = rendered.iter().map(|l| l.height).sum::<usize>() + pad * 2;
    let mut gray = vec![255u8; w * h];
    let mut y0 = pad;
    for li in &rendered {
        for y in 0..li.height {
            for x in 0..li.width {
                let s = &li.rgba[(y * li.width + x) * 4..][..4];
                let a = s[3] as u32;
                // Luminance of the glyph colour; outline glyphs are white ink -> black on paper.
                let lum = if s[0] == 255 && s[1] == 255 && s[2] == 255 {
                    0
                } else {
                    (s[0] as u32 * 3 + s[1] as u32 * 6 + s[2] as u32) / 10
                };
                let v = (255 * (255 - a) + lum * a) / 255;
                gray[(y0 + y) * w + pad + x] = v as u8;
            }
        }
        y0 += li.height;
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
        enc.set_color(png::ColorType::Grayscale);
        enc.set_depth(png::BitDepth::Eight);
        let mut wr = enc.write_header().ok()?;
        wr.write_image_data(&gray).ok()?;
    }
    Some(out)
}

fn is_rtl_script(s: Script) -> bool {
    matches!(
        s,
        Script::Arabic | Script::Hebrew | Script::Syriac | Script::Thaana | Script::Nko
            | Script::Samaritan | Script::Mandaic | Script::Adlam
    )
}

/// Paragraph direction from the first strongly-directional character.
fn para_rtl(text: &str) -> bool {
    text.chars()
        .map(|c| c.script())
        .find(|s| !matches!(s, Script::Common | Script::Inherited | Script::Unknown))
        .map(is_rtl_script)
        .unwrap_or(false)
}

/// Split text into runs of one script (neutral characters join the current
/// run) and return them in visual order. This is a simplified bidi model that
/// is adequate for single-line specimens.
fn script_runs(text: &str, rtl_para: bool) -> Vec<(String, Script, bool)> {
    let mut runs: Vec<(String, Script, bool)> = Vec::new();
    for c in text.chars() {
        let sc = c.script();
        let neutral = matches!(sc, Script::Common | Script::Inherited | Script::Unknown);
        match runs.last_mut() {
            Some((r, s, _)) if neutral || *s == sc => r.push(c),
            Some((r, s, rtl)) if matches!(*s, Script::Common | Script::Inherited | Script::Unknown) => {
                r.push(c);
                *s = sc;
                *rtl = is_rtl_script(sc);
            }
            _ => runs.push((c.to_string(), sc, is_rtl_script(sc))),
        }
    }
    if runs.is_empty() {
        return runs;
    }
    for r in &mut runs {
        if matches!(r.1, Script::Common | Script::Inherited | Script::Unknown) {
            r.1 = Script::Latin;
            r.2 = rtl_para;
        }
    }
    if rtl_para {
        runs.reverse();
    }
    runs
}

fn srgb_to_linear(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn linear_to_srgb(v: f32) -> f32 {
    if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

/// Edge correction for text of colour `ink` drawn on `bg` (sRGB).
///
/// The screen mixes a glyph's soft edge pixels with the background as plain
/// averages of sRGB values. For dark text that looks right, but for light
/// text on a darker or coloured background the mixed edge pixels come out too
/// dark, which reads as a dark line around every letter. For light text this
/// table maps glyph coverage to the alpha that gives the brightness real
/// light mixing would give; dark text is left as it is.
pub fn edge_lut(bg: [u8; 3], ink: [u8; 3]) -> [u8; 256] {
    let luma = |c: [u8; 3]| {
        0.2126 * srgb_to_linear(c[0] as f32 / 255.0) + 0.7152 * srgb_to_linear(c[1] as f32 / 255.0) + 0.0722 * srgb_to_linear(c[2] as f32 / 255.0)
    };
    let (bl, il) = (luma(bg), luma(ink));
    let (bg_s, ink_s) = (linear_to_srgb(bl), linear_to_srgb(il));
    let mut t = [0u8; 256];
    for (i, out) in t.iter_mut().enumerate() {
        let c = i as f32 / 255.0;
        let a = if il <= bl || ink_s - bg_s < 1e-3 {
            c
        } else {
            (linear_to_srgb(bl + (il - bl) * c) - bg_s) / (ink_s - bg_s)
        };
        *out = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    t
}

/// Apply `edge_lut` to an image of white glyphs (colour glyphs are left alone).
pub fn apply_edge_lut(rgba: &mut [u8], lut: &[u8; 256]) {
    for p in rgba.chunks_exact_mut(4) {
        if p[0] == 255 && p[1] == 255 && p[2] == 255 {
            p[3] = lut[p[3] as usize];
        }
    }
}

/// Faint ring in the ink colour just outside each letter, `strength` 0 ..= 100.
///
/// Many monitors sharpen the picture, which adds a bright fringe next to dark
/// letters on light or coloured backgrounds (and a dark fringe next to light
/// letters). A slightly darkened ring where that fringe lands cancels it out.
/// Works on an RGBA image of white glyphs; colour glyphs are left alone.
pub fn edge_ring(rgba: &mut [u8], w: usize, h: usize, strength: u8) {
    if strength == 0 || w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return;
    }
    let white = |p: &[u8]| p[0] == 255 && p[1] == 255 && p[2] == 255;
    let mut a: Vec<f32> = rgba.chunks_exact(4).map(|p| if white(p) { p[3] as f32 } else { 0.0 }).collect();
    let orig = a.clone();
    // Two passes of a 3x3 box blur: a soft spread of about 2 pixels.
    for _ in 0..2 {
        let mut t = vec![0.0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let (x0, x1) = (x.saturating_sub(1), (x + 1).min(w - 1));
                t[y * w + x] = (x0..=x1).map(|i| a[y * w + i]).sum::<f32>() / 3.0;
            }
        }
        for y in 0..h {
            for x in 0..w {
                let (y0, y1) = (y.saturating_sub(1), (y + 1).min(h - 1));
                a[y * w + x] = (y0..=y1).map(|j| t[j * w + x]).sum::<f32>() / 3.0;
            }
        }
    }
    let k = strength.min(100) as f32 / 100.0 * 1.2;
    for (i, p) in rgba.chunks_exact_mut(4).enumerate() {
        let ring = a[i] * k;
        if ring > orig[i] + 0.5 && (p[3] == 0 || white(p)) {
            p[0] = 255;
            p[1] = 255;
            p[2] = 255;
            p[3] = ring.round().min(255.0) as u8;
        }
    }
}
