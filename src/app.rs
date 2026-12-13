//! The single-window UI: one thin toolbar and a dense specimen grid.

use eframe::egui;
use egui::{Color32, Key, Pos2, Rect, Sense, Stroke, Vec2};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use typorust::classify::{self, Origin};
use typorust::db::{self, Category, Face, FaceKey};
use typorust::render::{FontStore, LineSpec, Renderer};
use typorust::scan::{self, ScanMsg};
use typorust::settings::{Settings, Sort, Theme};
use typorust::tempview;
use typorust::vision::{self, JobControl, JobItem, JobMsg, ModelInfo};

const PAD: f32 = 5.0;
const LABEL_H: f32 = 14.0;
const RENDER_BUDGET_MS: f32 = 10.0;
const SAMPLE_BATCH: usize = 12;
const THUMB_TEXT: &str = "Aa Bg Qr 123";
const CARD_MARGIN: f32 = 8.0;
const CARD_GAP: f32 = 10.0;
const CARD_HEADER: f32 = 22.0;
const CARD_PAD: f32 = 4.0;
const CARD_FOOTER: f32 = 24.0;

/// Values shared by every cell drawn in one frame.
struct CellCtx {
    ppp: f32,
    spec_h: f32,
    text: String,
    px_phys: f32,
    ink: Color32,
    /// Colour the specimens sit on (cards, or the page in list view).
    surface: Color32,
    label_color: Color32,
    sel_color: Color32,
    mark_fill: Color32,
    warn: Color32,
    frame_start: std::time::Instant,
    cat_list: Vec<(String, String)>,
    temp_info: Option<(HashSet<String>, HashSet<String>)>,
    has_last_view: bool,
    /// "Go to setting" entries for the specimen right-click menu.
    settings_items: Vec<(SetTarget, &'static str)>,
}

/// Interactions collected while drawing cells.
#[derive(Default)]
struct CellOut {
    clicked: Option<FaceKey>,
    dbl: Option<FaceKey>,
    menu: Option<(FaceKey, MenuAction)>,
    pending: bool,
    /// Family card header clicked in mark mode: group index.
    family: Option<usize>,
}

// ---------------------------------------------------------------- textures

#[derive(Clone, PartialEq, Eq, Hash)]
struct TexKey {
    face: FaceKey,
    text: u64,
    px: u32,
    max_w: u32,
    /// Background and ink the edges were tuned for.
    edge: [u8; 6],
    ring: u8,
}

struct TexEntry {
    tex: egui::TextureHandle,
    size: [usize; 2],
    missing: Vec<[f32; 4]>,
    used_sample: bool,
    last_frame: u64,
}

/// Rendered specimen ready to paint.
struct Spec {
    id: egui::TextureId,
    size: [usize; 2],
    missing: Vec<[f32; 4]>,
    used_sample: bool,
}

/// Get (rendering if allowed) the texture for one specimen line.
#[allow(clippy::too_many_arguments)]
fn specimen(
    store: &mut FontStore,
    renderer: &mut Renderer,
    cache: &mut HashMap<TexKey, TexEntry>,
    frame: u64,
    ctx: &egui::Context,
    f: &Face,
    text: &str,
    px_phys: f32,
    max_w_phys: usize,
    may_render: bool,
    (bg, ink): (Color32, Color32),
    ring: u8,
) -> Option<Spec> {
    let edge = [bg.r(), bg.g(), bg.b(), ink.r(), ink.g(), ink.b()];
    let tk = TexKey { face: f.key.clone(), text: hash_str(text), px: px_phys as u32, max_w: max_w_phys as u32, edge, ring };
    if !cache.contains_key(&tk) {
        if !may_render {
            return None;
        }
        let img = store.get(f.path()).and_then(|d| {
            renderer.line(&d, f.key.face_index, &LineSpec {
                text,
                sample: &f.meta.sample,
                px: px_phys,
                max_width: max_w_phys,
                coords: &f.meta.coords,
            })
        });
        let mut img = img.unwrap_or_default();
        typorust::render::apply_edge_lut(&mut img.rgba, &typorust::render::edge_lut([edge[0], edge[1], edge[2]], [edge[3], edge[4], edge[5]]));
        typorust::render::edge_ring(&mut img.rgba, img.width, img.height, ring);
        let (w, h) = (img.width.max(1), img.height.max(1));
        let ci = if img.rgba.is_empty() {
            egui::ColorImage::new([1, 1], vec![Color32::TRANSPARENT])
        } else {
            egui::ColorImage::from_rgba_unmultiplied([w, h], &img.rgba)
        };
        let tex = ctx.load_texture(format!("s{}", f.key.short()), ci, egui::TextureOptions::LINEAR);
        cache.insert(tk.clone(), TexEntry { tex, size: [w, h], missing: img.missing, used_sample: img.used_sample, last_frame: frame });
    }
    let e = cache.get_mut(&tk)?;
    e.last_frame = frame;
    Some(Spec { id: e.tex.id(), size: e.size, missing: e.missing.clone(), used_sample: e.used_sample })
}

fn hash_str(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// Case-insensitive sort key that ignores leading punctuation (e.g. the
/// "." prefix of hidden macOS UI fonts).
fn sort_key(s: &str) -> String {
    s.trim_start_matches(|c: char| !c.is_alphanumeric()).to_lowercase()
}

use typorust::fontmeta::group_name;

fn mark_id(k: &FaceKey) -> String {
    format!("{}:{}:{}", k.hash, k.face_index, k.instance)
}

/// A keyboard shortcut stored in settings as text, e.g. "Ctrl+Shift+Backslash".
#[derive(Clone, Copy, PartialEq)]
struct Shortcut {
    ctrl: bool,
    shift: bool,
    alt: bool,
    key: Key,
}

impl Shortcut {
    fn parse(s: &str) -> Option<Self> {
        let mut sc = Shortcut { ctrl: false, shift: false, alt: false, key: Key::Backslash };
        let mut key = None;
        for part in s.split('+').map(str::trim).filter(|p| !p.is_empty()) {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => sc.ctrl = true,
                "shift" => sc.shift = true,
                "alt" => sc.alt = true,
                _ => key = Key::from_name(part),
            }
        }
        sc.key = key?;
        Some(sc)
    }

    /// Stored form (key names, parseable).
    fn to_setting(self) -> String {
        self.join(self.key.name())
    }

    /// Shown to the user (key symbols, e.g. "Ctrl+Shift+\").
    fn label(self) -> String {
        self.join(self.key.symbol_or_name())
    }

    fn join(self, key: &str) -> String {
        let mut v = Vec::new();
        if self.ctrl {
            v.push("Ctrl");
        }
        if self.shift {
            v.push("Shift");
        }
        if self.alt {
            v.push("Alt");
        }
        v.push(key);
        v.join("+")
    }

    fn matches(self, key: Key, physical: Option<Key>, m: egui::Modifiers) -> bool {
        (key == self.key || physical == Some(self.key)) && m.ctrl == self.ctrl && m.shift == self.shift && m.alt == self.alt
    }
}

fn is_modifier(k: Key) -> bool {
    matches!(
        k,
        Key::ShiftLeft | Key::ShiftRight | Key::ControlLeft | Key::ControlRight | Key::AltLeft | Key::AltRight | Key::SuperLeft | Key::SuperRight
    )
}

/// Remove and count pressed-key events that satisfy `f(logical, physical, modifiers)`.
fn take_keys(ctx: &egui::Context, f: impl Fn(Key, Option<Key>, egui::Modifiers) -> bool) -> usize {
    ctx.input_mut(|i| {
        let mut n = 0;
        i.events.retain(|e| match e {
            egui::Event::Key { key, physical_key, pressed: true, modifiers, .. } if f(*key, *physical_key, *modifiers) => {
                n += 1;
                false
            }
            _ => true,
        });
        n
    })
}

/// Paint an eye (crossed out when `hidden`) inside `rect`.
fn paint_eye(p: &egui::Painter, rect: Rect, color: Color32, hidden: bool) {
    let c = rect.center();
    let (w, h) = (8.0, 4.6);
    let stroke = Stroke::new(1.4, color);
    let mut pts = Vec::new();
    for i in 0..=16 {
        let x = -w + 2.0 * w * i as f32 / 16.0;
        pts.push(c + Vec2::new(x, -h * (1.0 - (x / w).powi(2))));
    }
    for i in (0..=16).rev() {
        let x = -w + 2.0 * w * i as f32 / 16.0;
        pts.push(c + Vec2::new(x, h * (1.0 - (x / w).powi(2))));
    }
    p.add(egui::Shape::closed_line(pts, stroke));
    p.circle_filled(c, 2.3, color);
    if hidden {
        p.line_segment([c + Vec2::new(-8.0, 7.0), c + Vec2::new(8.0, -7.0)], Stroke::new(1.6, color));
    }
}

fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

/// Composite a (premultiplied, possibly translucent) colour over an opaque base.
fn over(c: Color32, base: Color32) -> Color32 {
    let k = 1.0 - c.a() as f32 / 255.0;
    let m = |x: u8, y: u8| (x as f32 + y as f32 * k).round().min(255.0) as u8;
    Color32::from_rgb(m(c.r(), base.r()), m(c.g(), base.g()), m(c.b(), base.b()))
}

fn luminance(c: Color32) -> f32 {
    (0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32) / 255.0
}

/// Text/specimen colour that reads well on `surface`.
fn ink_on(surface: Color32) -> Color32 {
    if luminance(surface) > 0.5 { Color32::from_gray(18) } else { Color32::from_gray(238) }
}

#[derive(Clone, Copy, PartialEq)]
enum ColorField {
    PageBg,
    CardBg,
    CardLine,
    ToolbarBg,
}

impl ColorField {
    const ALL: [ColorField; 4] = [ColorField::PageBg, ColorField::CardBg, ColorField::CardLine, ColorField::ToolbarBg];
    fn label(self) -> &'static str {
        match self {
            ColorField::PageBg => "Page background",
            ColorField::CardBg => "Card background",
            ColorField::CardLine => "Card line",
            ColorField::ToolbarBg => "Toolbar background",
        }
    }
    fn get(self, p: &typorust::settings::Palette) -> Option<[u8; 3]> {
        match self {
            ColorField::PageBg => p.page_bg,
            ColorField::CardBg => p.card_bg,
            ColorField::CardLine => p.card_line,
            ColorField::ToolbarBg => p.toolbar_bg,
        }
    }
    fn slot(self, p: &mut typorust::settings::Palette) -> &mut Option<[u8; 3]> {
        match self {
            ColorField::PageBg => &mut p.page_bg,
            ColorField::CardBg => &mut p.card_bg,
            ColorField::CardLine => &mut p.card_line,
            ColorField::ToolbarBg => &mut p.toolbar_bg,
        }
    }
}

/// Resolved colours for this frame.
#[derive(Clone, Copy)]
struct Colors {
    page: Color32,
    card: Color32,
    line: Color32,
    toolbar: Color32,
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

// ------------------------------------------------------------- app state

#[derive(Default)]
struct VisionUi {
    models: Vec<ModelInfo>,
    discover_msg: String,
    test_msg: String,
    job_rx: Option<Receiver<JobMsg>>,
    ctrl: Option<Arc<JobControl>>,
    progress: String,
    test_rx: Option<Receiver<String>>,
    discover_rx: Option<Receiver<(Vec<ModelInfo>, String)>>,
    /// Unix time the most recent batch started (for "last batch" listing).
    batch_started: i64,
    results_filter: ResultsFilter,
    confirm_clear: bool,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum ResultsFilter {
    LastBatch,
    Suggestions,
    #[default]
    All,
}

/// A folder or zip opened for a quick look, outside the library.
struct TempState {
    source: PathBuf,
    /// Number of font families (grouped by name) in the source.
    families: usize,
    files: usize,
    problems: Vec<(String, String)>,
    /// Faces of the library, restored when the temporary view closes.
    library: Vec<Face>,
    /// File data per virtual path (for installing).
    data: HashMap<PathBuf, (String, Arc<Vec<u8>>)>,
    marks: HashSet<String>,
    /// Earlier / undone mark sets for Ctrl+Z / Ctrl+Y.
    undo: Vec<HashSet<String>>,
    redo: Vec<HashSet<String>>,
    /// Last clicked typeface, the start of a Shift+click range.
    anchor: Option<FaceKey>,
    mark_mode: bool,
    /// Content hashes already installed (system or user).
    installed: HashSet<String>,
    confirm_install: bool,
    confirm_unmark: bool,
    install_report: Option<String>,
}

pub struct App {
    s: Settings,
    saved: String,
    db_path: PathBuf,
    conn: rusqlite::Connection,
    faces: Vec<Face>,
    cats: Vec<Category>,
    visible: Vec<usize>,
    dirty: bool,
    search: String,
    store: FontStore,
    renderer: Renderer,
    tex: HashMap<TexKey, TexEntry>,
    frame_no: u64,
    selected: Option<FaceKey>,
    scan_rx: Option<Receiver<ScanMsg>>,
    scan_msg: String,
    settings_open: bool,
    details: Option<FaceKey>,
    focus_search: bool,
    scroll_to_selected: bool,
    last_cols: usize,
    vision: VisionUi,
    new_cat_name: String,
    problems: Vec<(String, String, String)>,
    status: String,
    startup: std::time::Instant,
    first_paint_logged: bool,
    perf: String,
    temp: Option<TempState>,
    open_error: Option<String>,
    /// Which shortcut is being recorded: 0 = hide names, 1..=3 = views.
    capturing_shortcut: Option<usize>,
    /// Typefaces matching the search box only (any category), sorted.
    search_hits: Vec<usize>,
    /// Cards view: visible typefaces grouped by font family, in order.
    groups: Vec<(String, Vec<usize>)>,
    /// Categories view: (view id, name, count, sample typefaces).
    cat_cards: Vec<(String, String, usize, Vec<usize>)>,
    /// Cards view: layout inputs of the last frame and the family at the top,
    /// so a re-layout (resize, size, columns) keeps that family in view.
    cards_anchor: (u64, usize),
    /// "See other N" from the Categories view: (category before, scroll) for Backspace.
    back: Option<(String, f32)>,
    cats_restore: Option<f32>,
    /// Colour being edited in Settings, and its wheel state.
    editing_color: Option<ColorField>,
    wheel_state: Option<egui::ecolor::Hsva>,
    /// Eyedropper target and whether the mouse was released since starting.
    eyedrop: Option<(ColorField, bool)>,
    /// Open glyph viewer window.
    glyph_view: Option<GlyphView>,
    /// Earlier views for "Reset to last view" (newest last), the view now
    /// in effect, and since when the view has been changing.
    view_hist: Vec<ViewSnap>,
    view_cur: Option<ViewSnap>,
    view_changing: Option<std::time::Instant>,
    /// New custom preview text being typed in Settings.
    new_preview: String,
    /// Theme last handed to egui (the setting can change from several places).
    applied_theme: Option<Theme>,
    /// Which drawing engine this run started with.
    running_directx: bool,
    /// Setting shown highlighted in Settings (from a right-click menu), and
    /// whether Settings still has to scroll to it.
    settings_focus: Option<SetTarget>,
    focus_scroll: bool,
    /// Width (points) available to one specimen line, and the width of the
    /// whole view, from the last frame.
    last_text_w: f32,
    last_view_w: f32,
    /// Size before and after the last automatic sizing, for its Undo.
    auto_undo: Option<(f32, f32)>,
}

/// A setting in the Settings window that a right-click menu can jump to.
#[derive(Clone, Copy, PartialEq)]
enum SetTarget {
    Color(ColorField),
    CardLine,
    FamilyNames,
    FontNames,
    Theme,
    Order,
    PerCategoryCard,
    Separators,
    Shortcuts,
    PreviewTexts,
    EdgeRing,
}

/// What a right-click menu on a card, bar or the page chose.
#[derive(Clone, Copy)]
enum Pick {
    Set(SetTarget),
    View(ViewAct),
}

/// "Go to setting" entries followed by the view resets.
fn pick_menu(ui: &mut egui::Ui, items: &[(SetTarget, &str)], has_last: bool) -> Option<Pick> {
    let mut a = None;
    for (t, label) in items {
        if ui.button(*label).on_hover_text("Opens Settings at this option").clicked() {
            a = Some(Pick::Set(*t));
        }
    }
    if !items.is_empty() {
        ui.separator();
    }
    if let Some(v) = view_menu_items(ui, has_last) {
        a = Some(Pick::View(v));
    }
    if a.is_some() {
        ui.close();
    }
    a
}

/// Start of a block in Settings that can be highlighted (see `hl_end`).
fn hl_begin(ui: &egui::Ui) -> (egui::layers::ShapeIdx, f32) {
    (ui.painter().add(egui::Shape::Noop), ui.cursor().min.y)
}

/// What "Reset to last view" brings back.
#[derive(Clone)]
struct ViewSnap {
    view: String,
    columns: u8,
    px: f32,
    category: String,
    sort: Sort,
    names_hidden: bool,
    theme: Theme,
    colors_light: typorust::settings::Palette,
    colors_dark: typorust::settings::Palette,
    card_line_width: f32,
    label_contrast: u8,
    family_contrast: u8,
    category_card_count: u8,
    show_separators: bool,
    system_in_views: bool,
    /// Preview text, kept only by "Reset to default view" so going back
    /// restores it; ordinary typing is not part of the view history.
    text: Option<String>,
}

impl ViewSnap {
    /// Same view, ignoring the stored preview text.
    fn same(&self, o: &ViewSnap) -> bool {
        self.view == o.view
            && self.columns == o.columns
            && self.px == o.px
            && self.category == o.category
            && self.sort == o.sort
            && self.names_hidden == o.names_hidden
            && self.theme == o.theme
            && self.colors_light == o.colors_light
            && self.colors_dark == o.colors_dark
            && self.card_line_width == o.card_line_width
            && self.label_contrast == o.label_contrast
            && self.family_contrast == o.family_contrast
            && self.category_card_count == o.category_card_count
            && self.show_separators == o.show_separators
            && self.system_in_views == o.system_in_views
    }
}

/// Glyph viewer for one typeface.
struct GlyphView {
    title: String,
    data: Arc<Vec<u8>>,
    face_index: u32,
    coords: Vec<i16>,
    set: typorust::glyphs::GlyphSet,
    scripts: Vec<String>,
    show_other: bool,
    cell: f32,
    tex: HashMap<(u16, u32), egui::TextureHandle>,
    scale: swash::scale::ScaleContext,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let s = Settings::load();
        let db_path = typorust::settings::data_dir().join("index.sqlite");
        let conn = db::open(&db_path).expect("open index database");
        install_ui_font(&cc.egui_ctx);
        let mut app = Self {
            saved: String::new(),
            s,
            db_path,
            conn,
            faces: Vec::new(),
            cats: Vec::new(),
            visible: Vec::new(),
            dirty: true,
            search: String::new(),
            store: FontStore::new(384 << 20),
            renderer: Renderer::new(),
            tex: HashMap::new(),
            frame_no: 0,
            selected: None,
            scan_rx: None,
            scan_msg: String::new(),
            settings_open: false,
            details: None,
            focus_search: false,
            scroll_to_selected: false,
            last_cols: 4,
            vision: VisionUi::default(),
            new_cat_name: String::new(),
            problems: Vec::new(),
            status: String::new(),
            startup: std::time::Instant::now(),
            first_paint_logged: false,
            perf: String::new(),
            temp: None,
            open_error: None,
            capturing_shortcut: None,
            search_hits: Vec::new(),
            groups: Vec::new(),
            cat_cards: Vec::new(),
            cards_anchor: (0, 0),
            back: None,
            cats_restore: None,
            editing_color: None,
            wheel_state: None,
            glyph_view: None,
            view_hist: Vec::new(),
            view_cur: None,
            view_changing: None,
            new_preview: String::new(),
            applied_theme: None,
            running_directx: cc.wgpu_render_state.is_some(),
            settings_focus: None,
            focus_scroll: false,
            last_text_w: 0.0,
            last_view_w: 0.0,
            auto_undo: None,
            eyedrop: None,
        };
        // Save once so migrations are persisted.
        let _ = app.s.save();
        app.saved = serde_json::to_string(&app.s).unwrap_or_default();
        app.apply_theme(&cc.egui_ctx);
        app.applied_theme = Some(app.s.theme);
        app.reload();
        app.start_scan(&cc.egui_ctx);
        // `TypoRust <folder|zip>` (e.g. "Open with") opens a temporary view.
        if let Some(arg) = std::env::args_os().nth(1) {
            let p = PathBuf::from(arg);
            if p.exists() {
                app.open_temp(&p);
            }
        } else if let Some(p) = app.s.temp_open.clone().map(PathBuf::from) {
            // Reopen the temporary view that was open when the app closed.
            if p.exists() {
                app.open_temp(&p);
            } else {
                app.s.temp_open = None;
            }
        }
        app
    }

    fn apply_theme(&self, ctx: &egui::Context) {
        ctx.set_theme(match self.s.theme {
            Theme::System => egui::ThemePreference::System,
            Theme::Light => egui::ThemePreference::Light,
            Theme::Dark => egui::ThemePreference::Dark,
        });
        // egui paints a fade in the page colour over the edges of scroll
        // areas; over coloured cards it shows as a haze around the letters.
        ctx.all_styles_mut(|st| st.spacing.scroll.fade.strength = 0.0);
    }

    /// Library faces, whether or not a temporary view is showing.
    fn library(&self) -> &Vec<Face> {
        match &self.temp {
            Some(t) => &t.library,
            None => &self.faces,
        }
    }

    fn reload(&mut self) {
        let t0 = std::time::Instant::now();
        let faces = db::load_faces(&self.conn).unwrap_or_default();
        let n = faces.len();
        match &mut self.temp {
            Some(t) => t.library = faces,
            None => self.faces = faces,
        }
        self.cats = db::categories(&self.conn).unwrap_or_default();
        self.problems = db::problem_files(&self.conn).unwrap_or_default();
        self.dirty = true;
        self.perf = format!("index load {n} typefaces in {} ms", t0.elapsed().as_millis());
    }

    fn start_scan(&mut self, ctx: &egui::Context) {
        if self.scan_rx.is_some() {
            return;
        }
        let (tx, rx) = channel();
        let db_path = self.db_path.clone();
        let folders = self.s.folders.clone();
        let inc = self.s.include_installed;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = scan::scan(&db_path, &folders, inc, Some(&tx), Arc::new(AtomicBool::new(false)));
            if let Err(e) = r {
                let _ = tx.send(ScanMsg::Error(e));
            }
            ctx.request_repaint();
        });
        self.scan_rx = Some(rx);
        self.scan_msg = "Indexing…".into();
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let mut finished = false;
        if let Some(rx) = &self.scan_rx {
            for m in rx.try_iter() {
                match m {
                    ScanMsg::Progress { done, total, .. } => self.scan_msg = format!("Indexing {done}/{total}"),
                    ScanMsg::Finished { files, faces_new, problems, millis } => {
                        self.status = format!("Indexed {files} files ({faces_new} new typefaces, {problems} not loadable) in {millis} ms");
                        finished = true;
                    }
                    ScanMsg::Error(e) => {
                        self.status = format!("Scan error: {e}");
                        finished = true;
                    }
                }
            }
            if !finished {
                ctx.request_repaint_after(std::time::Duration::from_millis(150));
            }
        }
        if finished {
            self.scan_rx = None;
            self.scan_msg.clear();
            self.reload();
            if let Some(t) = &mut self.temp {
                t.installed = installed_hashes(&t.library);
            }
        }
        let mut reload = false;
        if let Some(rx) = &self.vision.job_rx {
            let mut done = false;
            for m in rx.try_iter() {
                match m {
                    JobMsg::Progress { done: d, total, ok, failed, skipped, last } => {
                        self.vision.progress = format!("{d} of {total} · answered {ok} · failed {failed} · already done {skipped}\n{last}");
                        reload = true;
                    }
                    JobMsg::Finished { done: d, ok, failed, skipped, cancelled, secs } => {
                        self.vision.progress = format!(
                            "{} {d} typefaces in {secs:.0} s · answered {ok} · failed {failed} · already done {skipped}",
                            if cancelled { "Cancelled after" } else { "Finished" }
                        );
                        done = true;
                        reload = true;
                    }
                }
            }
            if done {
                self.vision.job_rx = None;
                self.vision.ctrl = None;
            }
        }
        if reload {
            self.reload();
        }
        if let Some(rx) = &self.vision.test_rx {
            if let Ok(m) = rx.try_recv() {
                self.vision.test_msg = m;
                self.vision.test_rx = None;
            }
        }
        if let Some(rx) = &self.vision.discover_rx {
            if let Ok((models, msg)) = rx.try_recv() {
                self.vision.models = models;
                self.vision.discover_msg = msg;
                self.vision.discover_rx = None;
            }
        }
    }

    // ------------------------------------------------------------ model

    fn resolve(&self, id: &str) -> String {
        let mut cur = id.to_string();
        for _ in 0..8 {
            match self.cats.iter().find(|c| c.id == cur).and_then(|c| c.merged_into.clone()) {
                Some(n) => cur = n,
                None => break,
            }
        }
        cur
    }

    /// Is this typeface's AI result currently applied?
    fn ai_applied(&self, f: &Face) -> bool {
        f.manual.is_none()
            && !classify::is_deterministic(&f.rule_cat)
            && f.ai.as_ref().is_some_and(|a| {
                a.status == "ok" && self.s.vision.auto_apply && a.confidence >= self.s.vision.threshold
            })
    }

    /// Effective category and its provenance. Manual choices always win;
    /// symbols, non-Latin and monospace stay metadata-based; AI results apply
    /// only when auto-apply is on and confidence meets the setting.
    fn effective(&self, f: &Face) -> (String, &'static str) {
        if let Some(m) = &f.manual {
            return (self.resolve(m), "your choice");
        }
        if self.ai_applied(f) {
            return (self.resolve(&f.ai.as_ref().unwrap().category), "AI");
        }
        (self.resolve(&f.rule_cat), "font metadata")
    }

    /// Tags: from metadata rules, plus AI tags when the AI result is in use
    /// (applied automatically or accepted by you).
    fn tags(&self, f: &Face) -> Vec<String> {
        let mut t = f.rule_tags.clone();
        if let Some(ai) = &f.ai {
            let accepted = f.manual.as_deref().is_some_and(|m| self.resolve(m) == self.resolve(&ai.category));
            if ai.status == "ok" && (self.ai_applied(f) || accepted) {
                for x in &ai.tags {
                    if !t.contains(x) {
                        t.push(x.clone());
                    }
                }
            }
        }
        t
    }

    fn cat_name(&self, id: &str) -> String {
        let id = self.resolve(id);
        self.cats
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.name.clone())
            .unwrap_or(id)
    }

    fn included(&self, id: &str) -> bool {
        self.cats.iter().find(|c| c.id == id).map(|c| c.include_in_all).unwrap_or(true)
    }

    fn view_label(&self, view: &str) -> String {
        match view {
            "everything" => "All fonts".into(),
            "all" => "All design fonts".into(),
            "system" => "System Fonts".into(),
            v if v.starts_with("tag:") => format!("Tag: {}", &v[4..]),
            id => self.cat_name(id),
        }
    }

    fn matches_view(&self, f: &Face, view: &str) -> bool {
        if self.temp.is_some() && view != "everything" && !view.starts_with("tag:") {
            // In a temporary view origin does not matter; category filters still apply.
            if view == "all" || view == "system" {
                return true;
            }
            return self.effective(f).0 == self.resolve(view);
        }
        match view {
            "everything" => true,
            "system" => f.origin == Origin::System,
            "all" => f.origin != Origin::System && self.included(&self.effective(f).0),
            v if v.starts_with("tag:") => self.tags(f).iter().any(|t| t == &v[4..]),
            id => {
                self.effective(f).0 == self.resolve(id) && (f.origin != Origin::System || self.s.system_in_views)
            }
        }
    }

    fn count_view(&self, view: &str) -> usize {
        self.faces.iter().filter(|f| self.matches_view(f, view)).count()
    }

    fn refilter(&mut self) {
        let t0 = std::time::Instant::now();
        let q: Vec<String> = self.search.to_lowercase().split_whitespace().map(String::from).collect();
        let view = self.s.category.clone();
        let mut vis: Vec<usize> = (0..self.faces.len())
            .filter(|&i| {
                let f = &self.faces[i];
                if q.is_empty() {
                    return true;
                }
                let (cat, _) = self.effective(f);
                let hay = format!(
                    "{} {} {} {} {} {}",
                    f.meta.family,
                    f.meta.full_name,
                    f.meta.subfamily,
                    f.path().file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                    self.cat_name(&cat),
                    self.tags(f).join(" ")
                )
                .to_lowercase();
                q.iter().all(|w| hay.contains(w))
            })
            .collect();
        let faces = &self.faces;
        match self.s.sort {
            Sort::Family => vis.sort_by(|&a, &b| {
                let (fa, fb) = (&faces[a].meta, &faces[b].meta);
                sort_key(&group_name(&fa.family))
                    .cmp(&sort_key(&group_name(&fb.family)))
                    .then(sort_key(&fa.family).cmp(&sort_key(&fb.family)))
                    .then(fa.italic.cmp(&fb.italic))
                    .then(fa.weight.cmp(&fb.weight))
                    .then(fa.width.total_cmp(&fb.width))
                    .then(fa.subfamily.cmp(&fb.subfamily))
            }),
            Sort::Name => vis.sort_by_key(|&i| sort_key(&faces[i].meta.display_name())),
            Sort::Index => vis.sort_by(|&a, &b| faces[a].path().cmp(faces[b].path()).then(faces[a].key.cmp(&faces[b].key))),
        }
        self.search_hits = vis.clone();
        vis.retain(|&i| self.matches_view(&self.faces[i], &view));
        self.visible = vis;
        // Cards: group by font family, keeping the sort order of first appearance.
        let mut idx: HashMap<String, usize> = HashMap::new();
        let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
        for &i in &self.visible {
            let fam = group_name(&self.faces[i].meta.family);
            match idx.get(&fam.to_lowercase()) {
                Some(&g) => groups[g].1.push(i),
                None => {
                    idx.insert(fam.to_lowercase(), groups.len());
                    groups.push((fam, vec![i]));
                }
            }
        }
        self.groups = groups;
        // Categories: one card per category with a few samples from different families.
        let k = self.s.category_card_count.max(1) as usize;
        let mut views: Vec<(String, String)> = self.cats.iter().filter(|c| c.merged_into.is_none()).map(|c| (c.id.clone(), c.name.clone())).collect();
        if self.temp.is_none() {
            views.push(("system".into(), "System Fonts".into()));
        }
        let mut cards = Vec::new();
        for (id, name) in views {
            let hits: Vec<usize> = self.search_hits.iter().copied().filter(|&i| self.matches_view(&self.faces[i], &id)).collect();
            if hits.is_empty() {
                continue;
            }
            let mut seen = HashSet::new();
            let mut samples: Vec<usize> = hits.iter().copied().filter(|&i| seen.insert(self.faces[i].meta.family.to_lowercase())).take(k).collect();
            for &i in &hits {
                if samples.len() >= k {
                    break;
                }
                if !samples.contains(&i) {
                    samples.push(i);
                }
            }
            cards.push((id, name, hits.len(), samples));
        }
        self.cat_cards = cards;
        self.dirty = false;
        self.perf = format!("filter {} of {} in {:.1} ms", self.visible.len(), self.faces.len(), t0.elapsed().as_secs_f32() * 1000.0);
    }

    fn set_manual(&mut self, key: &FaceKey, cat: Option<&str>) {
        let _ = db::set_override(&self.conn, key, cat);
        if let Some(f) = self.faces.iter_mut().find(|f| &f.key == key) {
            f.manual = cat.map(String::from);
        }
        self.dirty = true;
    }

    fn all_tags(&self) -> Vec<(String, usize)> {
        let mut m: HashMap<String, usize> = HashMap::new();
        for f in &self.faces {
            for t in self.tags(f) {
                *m.entry(t).or_default() += 1;
            }
        }
        let mut v: Vec<_> = m.into_iter().collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    // ------------------------------------------------------- temporary view

    fn open_temp(&mut self, path: &Path) {
        if self.vision.job_rx.is_some() {
            self.open_error = Some("Wait for the classification batch to finish (or cancel it) before opening a temporary view.".into());
            return;
        }
        let src = match tempview::load(path) {
            Ok(s) => s,
            Err(e) => {
                self.open_error = Some(format!("{}: {e}", path.display()));
                return;
            }
        };
        self.close_temp();
        let mut faces = Vec::new();
        let mut data = HashMap::new();
        for tf in &src.fonts {
            self.store.pin(tf.virt_path.clone(), tf.data.clone());
            data.insert(tf.virt_path.clone(), (tf.file_name.clone(), tf.data.clone()));
            for m in &tf.metas {
                let rule = classify::rule_classify(m);
                faces.push(Face {
                    key: FaceKey { hash: tf.hash.clone(), face_index: m.face_index, instance: m.instance },
                    meta: m.clone(),
                    paths: vec![tf.virt_path.clone()],
                    origin: Origin::External,
                    origin_evidence: "temporary view (not added to your library)".into(),
                    rule_cat: rule.category,
                    rule_tags: rule.tags,
                    rule_reason: rule.reason,
                    manual: None,
                    ai: None,
                });
            }
        }
        // Dedupe identical copies inside the source.
        let mut seen = HashSet::new();
        faces.retain(|f| seen.insert(f.key.clone()));
        let source_key = path.display().to_string();
        let marks: HashSet<String> = self.s.temp_marks.get(&source_key).cloned().unwrap_or_default().into_iter().collect();
        let families = faces.iter().map(|f| group_name(&f.meta.family).to_lowercase()).collect::<HashSet<_>>().len();
        let library = std::mem::replace(&mut self.faces, faces);
        self.temp = Some(TempState {
            families,
            installed: installed_hashes(&library),
            library,
            source: path.to_path_buf(),
            files: src.fonts.len(),
            problems: src.problems,
            data,
            marks,
            undo: Vec::new(),
            redo: Vec::new(),
            anchor: None,
            mark_mode: true,
            confirm_install: false,
            confirm_unmark: false,
            install_report: None,
        });
        self.selected = None;
        self.dirty = true;
        self.s.temp_open = Some(source_key);
    }

    fn close_temp(&mut self) {
        self.s.temp_open = None;
        if let Some(t) = self.temp.take() {
            self.faces = t.library;
            self.store.unpin_all();
            self.tex.clear();
            self.selected = None;
            self.dirty = true;
        }
    }

    fn toggle_mark(&mut self, k: &FaceKey) {
        let Some(t) = &self.temp else { return };
        let mut ids = t.marks.clone();
        let id = mark_id(k);
        if !ids.remove(&id) {
            ids.insert(id);
        }
        self.set_marks(ids);
    }

    /// Change the marks as one undoable step.
    fn set_marks(&mut self, ids: HashSet<String>) {
        let Some(t) = &mut self.temp else { return };
        if t.marks == ids {
            return;
        }
        let old = std::mem::replace(&mut t.marks, ids);
        t.undo.push(old);
        if t.undo.len() > 500 {
            t.undo.remove(0);
        }
        t.redo.clear();
        self.store_marks();
    }

    /// Ctrl+Z (`redo` false) / Ctrl+Y (`redo` true) for marks.
    fn undo_marks(&mut self, redo: bool) {
        let Some(t) = &mut self.temp else { return };
        let (from, to) = if redo { (&mut t.redo, &mut t.undo) } else { (&mut t.undo, &mut t.redo) };
        if let Some(prev) = from.pop() {
            let cur = std::mem::replace(&mut t.marks, prev);
            to.push(cur);
            self.store_marks();
        }
    }

    /// Save the current marks so they survive restarts.
    fn store_marks(&mut self) {
        let Some(t) = &self.temp else { return };
        let key = t.source.display().to_string();
        let v: Vec<String> = t.marks.iter().cloned().collect();
        if v.is_empty() {
            self.s.temp_marks.remove(&key);
        } else {
            self.s.temp_marks.insert(key, v);
        }
    }

    /// Files (virtual path, file name, display name) behind the marked typefaces.
    fn marked_files(&self) -> Vec<(PathBuf, String, String, usize)> {
        let Some(t) = &self.temp else { return Vec::new() };
        let mut files: Vec<(PathBuf, String, String, usize)> = Vec::new();
        for f in self.faces.iter().filter(|f| t.marks.contains(&mark_id(&f.key))) {
            let p = f.path().to_path_buf();
            if let Some(e) = files.iter_mut().find(|e| e.0 == p) {
                e.3 += 1;
                continue;
            }
            let name = t.data.get(&p).map(|d| d.0.clone()).unwrap_or_default();
            files.push((p, name, f.meta.display_name(), 1));
        }
        files
    }

    fn install_marked(&mut self, ctx: &egui::Context) {
        let files = self.marked_files();
        let mut ok = 0;
        let mut already = 0;
        let mut errors = Vec::new();
        for (p, name, display, _) in &files {
            let Some((_, data)) = self.temp.as_ref().and_then(|t| t.data.get(p)) else { continue };
            let data = data.clone();
            match typorust::install::install_for_user(&typorust::install::InstallItem { file_name: name, display_name: display, data: &data }) {
                Ok(typorust::install::Outcome::Installed(_)) => ok += 1,
                Ok(typorust::install::Outcome::AlreadyInstalled(_)) => already += 1,
                Err(e) => errors.push(format!("{name}: {e}")),
            }
        }
        if ok > 0 {
            typorust::install::notify_font_change();
        }
        let mut report = format!("Installed {ok} file(s) for your Windows user.");
        if already > 0 {
            report.push_str(&format!(" {already} were already installed."));
        }
        if !errors.is_empty() {
            report.push_str(&format!("\nProblems:\n{}", errors.join("\n")));
        }
        if let Some(t) = &mut self.temp {
            t.install_report = Some(report);
        }
        // Refresh the library so the new fonts show as installed.
        self.start_scan(ctx);
    }

    // ------------------------------------------------------------ toolbar

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let mut open_folder = false;
        let mut open_zip = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let sr = ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search").desired_width(170.0));
            if self.focus_search {
                sr.request_focus();
                self.focus_search = false;
            }
            if sr.changed() {
                self.dirty = true;
            }
            let label = self.view_label(&self.s.category);
            let mut choice = self.s.category.clone();
            egui::ComboBox::from_id_salt("cat")
                .selected_text(label)
                .width(170.0)
                .height(700.0)
                .show_ui(ui, |ui| {
                    let mut views: Vec<(String, String)> = vec![
                        ("everything".into(), "All fonts".into()),
                        ("all".into(), "All design fonts".into()),
                    ];
                    for c in self.cats.iter().filter(|c| c.merged_into.is_none()) {
                        views.push((c.id.clone(), c.name.clone()));
                    }
                    if self.temp.is_none() {
                        views.push(("system".into(), "System Fonts".into()));
                    }
                    for (i, (id, name)) in views.into_iter().enumerate() {
                        if i == 2 {
                            ui.separator();
                        }
                        let n = self.count_view(&id);
                        ui.selectable_value(&mut choice, id, format!("{name}  ({n})"));
                    }
                    let tags = self.all_tags();
                    if !tags.is_empty() {
                        ui.separator();
                        ui.weak("Tags");
                        for (t, n) in tags {
                            ui.selectable_value(&mut choice, format!("tag:{t}"), format!("{t}  ({n})"));
                        }
                    }
                });
            if choice != self.s.category {
                self.s.category = choice;
                self.dirty = true;
            }
            let col_label = if self.s.columns == 0 { "Auto".to_string() } else { format!("{} col", self.s.columns) };
            egui::ComboBox::from_id_salt("cols").selected_text(col_label).width(56.0).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.s.columns, 0, "Auto");
                for n in 1..=8u8 {
                    ui.selectable_value(&mut self.s.columns, n, format!("{n}"));
                }
            });
            ui.add(egui::DragValue::new(&mut self.s.preview_px).range(8.0..=160.0).speed(0.3).suffix(" px"))
                .on_hover_text("Preview size (drag or type)");
            if ui.button("Auto").on_hover_text("Fit the preview text to the column width (Undo, Ctrl+Z or Reset to last view goes back)").clicked() {
                self.auto_size();
            }
            if self.auto_undo.is_some_and(|(_, new)| new == self.s.preview_px) {
                if ui.button("Undo").on_hover_text("Back to the size before Auto").clicked() {
                    self.undo_auto();
                }
            } else {
                self.auto_undo = None;
            }
            let has_digits = self.s.preview_text.trim_end().ends_with(typorust::settings::DIGITS);
            if ui
                .add(egui::Button::new(" # ").selected(has_digits))
                .on_hover_text("Add 0123456789 to the preview text (click again to remove)")
                .clicked()
            {
                self.toggle_digits();
            }
            let w = (ui.available_width() - 66.0 - 112.0 - if self.back.is_some() && self.s.view != "categories" { 100.0 } else { 0.0 }).max(80.0);
            let def = self.s.default_preview_text();
            // Up to 6 lines; the box shows 2 and scrolls (wheel or arrow keys).
            let two_rows = ui.fonts_mut(|f| f.row_height(&egui::TextStyle::Body.resolve(ui.style()))) * 2.0 + ui.spacing().button_padding.y * 2.0 + 4.0;
            let pv = egui::ScrollArea::vertical()
                .id_salt("preview_scroll")
                .max_height(two_rows)
                .min_scrolled_height(if self.s.preview_text.contains('\n') { two_rows } else { 0.0 })
                .auto_shrink([true, true])
                .show(ui, |ui| {
                    ui.add(egui::TextEdit::multiline(&mut self.s.preview_text).hint_text(def).desired_rows(1).desired_width(w - 24.0))
                        .on_hover_text("Preview text. Enter starts a new line (up to 6 lines; the box shows 2, scroll or use the arrow keys). Right-click for other texts; leave it empty for the default.")
                })
                .inner;
            if self.s.preview_text.matches('\n').count() > typorust::settings::MAX_BREAKS {
                self.s.preview_text = typorust::settings::limit_breaks(&self.s.preview_text);
            }
            if pv.lost_focus() && self.s.preview_text.trim().is_empty() {
                self.s.preview_text = self.s.default_preview_text();
            }
            self.preview_menu(&pv);
            let view_name = typorust::settings::VIEWS.iter().find(|v| v.0 == self.s.view).map(|v| v.1).unwrap_or("List");
            let hint: Vec<String> = typorust::settings::VIEWS
                .iter()
                .enumerate()
                .map(|(i, (_, n))| format!("{n} - {}", Shortcut::parse(&self.s.view_shortcuts[i]).map(|s| s.label()).unwrap_or_default()))
                .collect();
            let mut go_back = false;
            if self.back.is_some() && self.s.view != "categories" {
                go_back = ui.button("← Categories").on_hover_text("Back to the category overview, where you were (Backspace)").clicked();
            }
            let mut view = self.s.view.clone();
            egui::ComboBox::from_id_salt("view")
                .selected_text(view_name)
                .width(96.0)
                .show_ui(ui, |ui| {
                    for (i, (id, n)) in typorust::settings::VIEWS.iter().enumerate() {
                        let sc = Shortcut::parse(&self.s.view_shortcuts[i]).map(|s| s.label()).unwrap_or_default();
                        ui.selectable_value(&mut view, id.to_string(), format!("{n}    {sc}"));
                    }
                })
                .response
                .on_hover_text(format!("View\n{}", hint.join("\n")));
            if go_back || (view == "categories" && view != self.s.view && self.back.is_some()) {
                self.go_back();
            } else if view != self.s.view {
                self.s.view = view;
                self.scroll_to_selected = true;
            }
            let eye_h = ui.spacing().interact_size.y;
            let hidden = self.s.names_hidden;
            let shortcut = Shortcut::parse(&self.s.hide_names_shortcut).map(|s| s.label()).unwrap_or_default();
            let eye = ui
                .add(egui::Button::new("").min_size(Vec2::new(28.0, eye_h)).selected(hidden))
                .on_hover_text(format!("{} names - {shortcut}", if hidden { "Show" } else { "Hide" }));
            paint_eye(ui.painter(), eye.rect, ui.visuals().widgets.inactive.fg_stroke.color, hidden);
            if eye.clicked() {
                self.s.names_hidden = !self.s.names_hidden;
            }
            ui.menu_button("...", |ui| {
                if ui.button("Settings…").clicked() {
                    self.settings_open = true;
                    ui.close();
                }
                ui.menu_button("Temp view of folder/zip", |ui| {
                    if ui.button("Folder…").on_hover_text("Show only the fonts in a folder you pick. Nothing is added to your library or installed.").clicked() {
                        open_folder = true;
                        ui.close();
                    }
                    if ui.button("Zip file…").on_hover_text("Show the fonts inside a .zip without extracting it. Nothing is added to your library or installed.").clicked() {
                        open_zip = true;
                        ui.close();
                    }
                })
                .response
                .on_hover_text("Look at a folder or .zip of fonts without adding it to your library; mark fonts and install them if you like. You can also drag a folder or .zip onto the window.");
            });
        });
        if open_folder {
            if let Some(p) = rfd::FileDialog::new().pick_folder() {
                self.open_temp(&p);
            }
        }
        if open_zip {
            if let Some(p) = rfd::FileDialog::new().add_filter("Zip archive", &["zip"]).pick_file() {
                self.open_temp(&p);
            }
        }
    }

    /// Second strip, shown only while a temporary view is open.
    fn temp_bar(&mut self, ui: &mut egui::Ui) {
        let Some(t) = &self.temp else { return };
        let marked = t.marks.len();
        let label = format!("{}    {} families / {} files", t.source.display(), t.families, t.files);
        let info = format!(
            "Temporary view of this folder or zip: {} typefaces in {} files{}. Not added to your library; nothing is extracted to disk.",
            self.faces.len(),
            t.files,
            if t.problems.is_empty() { String::new() } else { format!(", {} unreadable", t.problems.len()) }
        );
        let mut mark_mode = t.mark_mode;
        let mut close = false;
        let mut mark_shown = false;
        let mut ask_unmark = false;
        let mut ask_install = false;
        ui.horizontal(|ui| {
            ui.label(label).on_hover_text(info);
            ui.separator();
            ui.toggle_value(&mut mark_mode, egui::RichText::new("Mark for install").strong())
                .on_hover_text("When on, a click marks or unmarks that typeface, Shift+click marks everything between the last click and this one, and Space toggles the selected one. Ctrl+Z / Ctrl+Y undo / redo marking. Marks are saved and survive restarts and view changes.");
            ui.label(format!("{marked} marked"));
            if ui.button("Mark all shown").on_hover_text("Adds every font currently shown (after search and category filters) to the marks.").clicked() {
                mark_shown = true;
            }
            if ui.add_enabled(marked > 0, egui::Button::new("Unmark all…")).on_hover_text("Removes all marks for this source (asks first).").clicked() {
                ask_unmark = true;
            }
            if ui.add_enabled(marked > 0, egui::Button::new(format!("Install {marked} marked…")))
                .on_hover_text("Installs the marked fonts for your Windows user (asks first). Original files are not changed. Undo in Windows Settings → Personalization → Fonts.")
                .clicked()
            {
                ask_install = true;
            }
            if ui.button("Close view").on_hover_text("Return to your library. Marks are kept.").clicked() {
                close = true;
            }
        });
        if let Some(t) = &mut self.temp {
            t.mark_mode = mark_mode;
            if ask_unmark {
                t.confirm_unmark = true;
            }
            if ask_install {
                t.confirm_install = true;
            }
        }
        if mark_shown {
            let mut ids = self.temp.as_ref().map(|t| t.marks.clone()).unwrap_or_default();
            for &i in &self.visible {
                ids.insert(mark_id(&self.faces[i].key));
            }
            self.set_marks(ids);
        }
        if close {
            self.close_temp();
        }
    }

    fn temp_dialogs(&mut self, ctx: &egui::Context) {
        let Some(t) = &self.temp else { return };
        let (ci, cu, report) = (t.confirm_install, t.confirm_unmark, t.install_report.clone());
        if cu {
            let mut yes = false;
            let mut no = false;
            egui::Window::new("Unmark all?").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label(format!("Remove all {} marks for this source?", t.marks.len()));
                ui.horizontal(|ui| {
                    yes = ui.button("Unmark all").clicked();
                    no = ui.button("Keep marks").clicked();
                });
            });
            if yes {
                self.set_marks(HashSet::new());
            }
            if yes || no {
                if let Some(t) = &mut self.temp {
                    t.confirm_unmark = false;
                }
            }
        }
        if ci {
            let files = self.marked_files();
            let typefaces: usize = files.iter().map(|f| f.3).sum();
            let already: Vec<bool> = files
                .iter()
                .map(|(p, ..)| {
                    self.temp.as_ref().and_then(|t| t.data.get(p).map(|d| t.installed.contains(&blake3::hash(&d.1).to_hex().to_string()))).unwrap_or(false)
                })
                .collect();
            let mut go = false;
            let mut cancel = false;
            egui::Window::new("Install marked fonts?").collapsible(false).resizable(true).default_width(640.0).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label(format!("{typefaces} marked typefaces come from {} font files:", files.len()));
                egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    for ((_, name, display, n), inst) in files.iter().zip(&already) {
                        let mut extra = if *n > 1 { format!(" ({n} marked typefaces)") } else { String::new() };
                        if *inst {
                            extra.push_str("  — already installed on this PC");
                        }
                        ui.label(format!("• {name} — {display}{extra}"));
                    }
                });
                ui.add_space(6.0);
                ui.label("What happens:");
                ui.weak("• Installed for your Windows user only. No administrator rights needed.");
                ui.weak("• Each file is copied into %LOCALAPPDATA%\\Microsoft\\Windows\\Fonts and registered, the same as Windows' \"Install\". Your original files and the zip are not changed.");
                ui.weak("• A file containing several typefaces installs all of them, even unmarked ones.");
                ui.weak("• Identical files that are already installed are skipped.");
                ui.weak("• Permanent until you uninstall: Windows Settings → Personalization → Fonts → choose the font → Uninstall.");
                ui.horizontal(|ui| {
                    go = ui.button(format!("Install {} files", files.len())).clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
            if go || cancel {
                if let Some(t) = &mut self.temp {
                    t.confirm_install = false;
                }
            }
            if go {
                self.install_marked(ctx);
            }
        }
        if let Some(r) = report {
            let mut ok = false;
            egui::Window::new("Install result").collapsible(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label(r);
                ok = ui.button("OK").clicked();
            });
            if ok {
                if let Some(t) = &mut self.temp {
                    t.install_report = None;
                }
            }
        }
    }

    // ------------------------------------------------------------ grid

    fn columns_for(&self, width: f32) -> usize {
        if self.s.columns > 0 {
            return self.s.columns as usize;
        }
        let target = (self.s.preview_px * 13.0).max(160.0);
        ((width / target).floor() as usize).clamp(1, 8)
    }

    fn palette(&self, dark: bool) -> &typorust::settings::Palette {
        if dark { &self.s.colors_dark } else { &self.s.colors_light }
    }

    fn colors(&self, ctx: &egui::Context) -> Colors {
        let v = ctx.global_style().visuals.clone();
        let p = self.palette(v.dark_mode);
        // Defaults: light = gray page (#DFDFDF) with white cards; dark = dark-gray page with black cards.
        let page = p.page_bg.map(rgb).unwrap_or(if v.dark_mode { Color32::from_gray(48) } else { Color32::from_gray(223) });
        let card = p.card_bg.map(rgb).unwrap_or(if v.dark_mode { Color32::BLACK } else { Color32::WHITE });
        Colors {
            page,
            card,
            line: p.card_line.map(rgb).unwrap_or(over(v.widgets.noninteractive.bg_stroke.color, card)),
            toolbar: p.toolbar_bg.map(rgb).unwrap_or(over(v.panel_fill, Color32::BLACK)),
        }
    }

    /// Family-name colour on a card (contrast 0 = same as the card).
    fn family_color_on(&self, surface: Color32) -> Color32 {
        let fg = if luminance(surface) > 0.5 { Color32::BLACK } else { Color32::WHITE };
        lerp_color(surface, fg, self.s.family_contrast.min(100) as f32 / 100.0)
    }

    /// Font-name colour on a given surface (contrast 0 = same as surface).
    fn label_color_on(&self, surface: Color32) -> Color32 {
        let fg = if luminance(surface) > 0.5 { Color32::BLACK } else { Color32::WHITE };
        let c = if self.s.names_hidden { 0 } else { self.s.label_contrast.min(100) };
        lerp_color(surface, fg, c as f32 / 100.0)
    }

    fn cell_ctx(&self, ui: &egui::Ui, surface: Color32) -> CellCtx {
        let ppp = ui.ctx().pixels_per_point();
        CellCtx {
            ppp,
            spec_h: (self.s.preview_px * 1.45 * self.preview_lines() * ppp).ceil() / ppp,
            text: self.preview_eff(),
            px_phys: (self.s.preview_px * ppp).round().max(4.0),
            ink: ink_on(surface),
            surface,
            label_color: self.label_color_on(surface),
            sel_color: ui.visuals().selection.stroke.color,
            mark_fill: ui.visuals().selection.bg_fill.gamma_multiply(0.45),
            warn: Color32::from_rgb(220, 90, 60),
            frame_start: std::time::Instant::now(),
            cat_list: self.cats.iter().filter(|c| c.merged_into.is_none()).map(|c| (c.id.clone(), c.name.clone())).collect(),
            temp_info: self.temp.as_ref().map(|t| (t.marks.clone(), t.installed.clone())),
            has_last_view: !self.view_hist.is_empty(),
            settings_items: {
                let mut v = vec![(SetTarget::FontNames, "Font-name contrast…")];
                if self.s.view == "list" {
                    v.extend(self.page_items());
                } else {
                    v.push((SetTarget::Color(ColorField::CardBg), "Card background colour…"));
                }
                v
            },
        }
    }

    fn row_h(&self, ctx: &egui::Context) -> f32 {
        let ppp = ctx.pixels_per_point();
        (self.s.preview_px * 1.45 * self.preview_lines() * ppp).ceil() / ppp + LABEL_H + PAD * 2.0
    }

    /// Draw one specimen cell (specimen, name, marks, selection, menu).
    fn draw_cell(&mut self, ui: &mut egui::Ui, cc: &CellCtx, out: &mut CellOut, fi: usize, rect: Rect) {
        let ctx = ui.ctx().clone();
        let ppp = cc.ppp;
        let max_w_phys = ((rect.width() - PAD * 2.0) * ppp).max(8.0) as usize;
        self.last_text_w = rect.width() - PAD * 2.0;
        let resp = ui.interact(rect, egui::Id::unique(("cell", fi, rect.left() as i32)), Sense::click());
        let f = &self.faces[fi];
        let key = f.key.clone();
        let marked = cc.temp_info.as_ref().is_some_and(|(m, _)| m.contains(&mark_id(&key)));
        if marked {
            ui.painter().rect_filled(rect.shrink(1.0), 0.0, cc.mark_fill);
        }
        let may = cc.frame_start.elapsed().as_secs_f32() * 1000.0 < RENDER_BUDGET_MS;
        let spec = specimen(&mut self.store, &mut self.renderer, &mut self.tex, self.frame_no, &ctx, f, &cc.text, cc.px_phys, max_w_phys, may, (cc.surface, cc.ink), self.s.edge_ring);
        let spec_rect = Rect::from_min_size(rect.min + Vec2::splat(PAD), Vec2::new(rect.width() - PAD * 2.0, cc.spec_h));
        let mut used_sample = false;
        match &spec {
            Some(sp) => {
                used_sample = sp.used_sample;
                let sz = Vec2::new(sp.size[0] as f32 / ppp, sp.size[1] as f32 / ppp);
                let r = Rect::from_min_size(spec_rect.min, sz);
                let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                let p = ui.painter().with_clip_rect(spec_rect.intersect(ui.clip_rect()));
                p.image(sp.id, r, uv, cc.ink);
                for m in &sp.missing {
                    let mr = Rect::from_min_size(spec_rect.min + Vec2::new(m[0] / ppp, m[1] / ppp), Vec2::new(m[2] / ppp, m[3] / ppp));
                    p.rect_stroke(mr, 0.0, Stroke::new(1.0, cc.warn), egui::StrokeKind::Inside);
                }
            }
            None => out.pending = true,
        }
        let mut label = f.meta.display_name();
        if used_sample {
            label.push_str("  · glyph sample");
        }
        if cc.temp_info.as_ref().is_some_and(|(_, inst)| inst.contains(&key.hash)) {
            label.push_str("  · already installed");
        }
        let label_pos = Pos2::new(rect.left() + PAD, rect.top() + PAD + cc.spec_h + 1.0);
        ui.painter().with_clip_rect(rect.shrink2(Vec2::new(PAD, 0.0)).intersect(ui.clip_rect())).text(
            label_pos,
            egui::Align2::LEFT_TOP,
            label,
            egui::FontId::proportional(11.0),
            cc.label_color,
        );
        if marked {
            ui.painter().rect_stroke(rect.shrink(1.0), 2.0, Stroke::new(2.0, cc.sel_color), egui::StrokeKind::Inside);
        }
        if self.selected.as_ref() == Some(&key) && !marked {
            ui.painter().rect_stroke(rect.shrink(1.0), 0.0, Stroke::new(1.0, cc.sel_color), egui::StrokeKind::Inside);
        }
        if resp.clicked() {
            out.clicked = Some(key.clone());
        }
        if resp.double_clicked() {
            out.dbl = Some(key.clone());
        }
        let has_manual = f.manual.is_some();
        let in_temp = cc.temp_info.is_some();
        resp.context_menu(|ui| {
            if let Some(a) = face_menu(ui, &cc.cat_list, has_manual, in_temp, marked, cc.has_last_view, &cc.settings_items) {
                out.menu = Some((key.clone(), a));
            }
        });
        if resp.secondary_clicked() {
            self.selected = Some(key.clone());
        }
    }

    /// Typefaces in the order they are shown in the current view.
    fn display_order(&self) -> Vec<usize> {
        match self.s.view.as_str() {
            "cards" => self.groups.iter().flat_map(|g| g.1.iter().copied()).collect(),
            "categories" => self.cat_cards.iter().flat_map(|c| c.3.iter().copied()).collect(),
            _ => self.visible.clone(),
        }
    }

    /// Shift+click: mark every typeface shown between `a` and `b` (inclusive).
    fn mark_range(&mut self, a: &FaceKey, b: &FaceKey) {
        let order = self.display_order();
        let pa = order.iter().position(|&i| &self.faces[i].key == a);
        let pb = order.iter().position(|&i| &self.faces[i].key == b);
        let (Some(pa), Some(pb)) = (pa, pb) else {
            self.toggle_mark(b);
            return;
        };
        let (lo, hi) = (pa.min(pb), pa.max(pb));
        let mut ids = self.temp.as_ref().map(|t| t.marks.clone()).unwrap_or_default();
        for &i in &order[lo..=hi] {
            ids.insert(mark_id(&self.faces[i].key));
        }
        self.set_marks(ids);
    }

    /// Return from "See other N" to the Categories view at the same scroll spot.
    fn go_back(&mut self) {
        if let Some((cat, off)) = self.back.take() {
            self.s.category = cat;
            self.s.view = "categories".into();
            self.cats_restore = Some(off);
            self.dirty = true;
        }
    }

    fn finish_cells(&mut self, ctx: &egui::Context, mut out: CellOut) {
        if ctx.input(|i| i.modifiers.alt) {
            if let Some(k) = out.clicked.take() {
                self.selected = Some(k.clone());
                self.open_glyphs(&k);
            }
        }
        if let Some(k) = out.clicked {
            if self.temp.as_ref().is_some_and(|t| t.mark_mode) {
                let shift = ctx.input(|i| i.modifiers.shift);
                let anchor = self.temp.as_ref().and_then(|t| t.anchor.clone());
                match anchor.filter(|_| shift) {
                    Some(a) => self.mark_range(&a, &k),
                    None => self.toggle_mark(&k),
                }
                if let Some(t) = &mut self.temp {
                    t.anchor = Some(k.clone());
                }
            }
            self.selected = Some(k);
        }
        if let Some(k) = out.dbl {
            self.details = Some(k);
        }
        if let Some(g) = out.family.filter(|&g| g < self.groups.len()) {
            if let Some(t) = &self.temp {
                let ids: Vec<String> = self.groups[g].1.iter().map(|&i| mark_id(&self.faces[i].key)).collect();
                let mut marks = t.marks.clone();
                if ids.iter().all(|id| marks.contains(id)) {
                    for id in &ids {
                        marks.remove(id);
                    }
                } else {
                    marks.extend(ids);
                }
                self.set_marks(marks);
            }
        }
        if let Some((k, a)) = out.menu {
            self.run_menu(ctx, k, a);
        }
        if out.pending {
            ctx.request_repaint();
        }
        if self.tex.len() > 1500 {
            let cutoff = self.frame_no.saturating_sub(120);
            self.tex.retain(|_, e| e.last_frame >= cutoff);
        }
    }

    fn empty_message(&self, ui: &mut egui::Ui) {
        ui.add_space(20.0);
        ui.vertical_centered(|ui| {
            let c = ink_on(self.colors(ui.ctx()).page).gamma_multiply(0.6);
            ui.colored_label(c, if self.scan_rx.is_some() { "Indexing fonts…" } else { "No fonts match." });
        });
    }

    fn main_view(&mut self, ui: &mut egui::Ui) {
        match self.s.view.as_str() {
            "cards" => self.cards_view(ui),
            "categories" => self.categories_view(ui),
            _ => self.grid(ui),
        }
    }

    fn grid(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let width = ui.available_width();
        self.last_view_w = width;
        let cols = self.columns_for(width);
        self.last_cols = cols;
        let cell_w = (width / cols as f32).floor();
        let row_h = self.row_h(&ctx);
        let n = self.visible.len();
        let rows = n.div_ceil(cols);
        let sep = ui.visuals().widgets.noninteractive.bg_stroke.color.gamma_multiply(0.5);
        if n == 0 {
            self.empty_message(ui);
            return;
        }
        let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("list");
        if self.scroll_to_selected {
            if let Some(pos) = self.selected.as_ref().and_then(|k| self.visible.iter().position(|&i| &self.faces[i].key == k)) {
                let row = pos / cols;
                let cur = ctx.data(|d| d.get_temp::<f32>(egui::Id::unique("grid_off"))).unwrap_or(0.0);
                let view_h = ui.available_height();
                let y = row as f32 * row_h;
                let off = if y < cur { y } else if y + row_h > cur + view_h { y + row_h - view_h } else { cur };
                area = area.vertical_scroll_offset(off);
            }
            self.scroll_to_selected = false;
        }
        let cc = self.cell_ctx(ui, self.colors(&ctx).page);
        let mut out = CellOut::default();
        let res = ui.scope(|ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            area.show_rows(ui, row_h, rows, |ui, range| {
                let top = ui.max_rect().top();
                let left = ui.max_rect().left();
                for r in range.clone() {
                    let y = top + (r - range.start) as f32 * row_h;
                    if self.s.show_separators && r > 0 {
                        ui.painter().hline(left..=left + width, y, Stroke::new(1.0, sep));
                    }
                    for c in 0..cols {
                        let idx = r * cols + c;
                        if idx >= n {
                            break;
                        }
                        let fi = self.visible[idx];
                        let rect = Rect::from_min_size(Pos2::new(left + c as f32 * cell_w, y), Vec2::new(cell_w, row_h));
                        ui.allocate_rect(rect, Sense::hover());
                        self.draw_cell(ui, &cc, &mut out, fi, rect);
                    }
                }
            })
        });
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("grid_off"), res.inner.state.clamped_offset().y));
        self.finish_cells(&ctx, out);
    }

    /// Bricklayer cards: one card per font family, placed into the shortest
    /// column; families taller than the window continue in a card to the right.
    fn cards_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if self.groups.is_empty() {
            self.empty_message(ui);
            return;
        }
        let width = ui.available_width();
        self.last_view_w = width;
        let view_h = ui.available_height();
        let cols = self.columns_for(width);
        self.last_cols = cols;
        let (margin, gap) = (CARD_MARGIN, CARD_GAP);
        let card_w = ((width - margin * 2.0 - gap * (cols as f32 - 1.0)) / cols as f32).floor().max(60.0);
        let row_h = self.row_h(&ctx);
        let m = typorust::layout::Metrics {
            cols,
            row_h,
            header_h: CARD_HEADER,
            pad: CARD_PAD,
            gap,
            max_card_h: (view_h - margin * 2.0).max(CARD_HEADER + CARD_PAD * 2.0 + row_h),
        };
        let counts: Vec<usize> = self.groups.iter().map(|g| g.1.len()).collect();
        let (cards, total) = typorust::layout::masonry(&counts, &m);
        let mark_mode = self.temp.as_ref().is_some_and(|t| t.mark_mode);
        let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("cards");
        let layout_key = hash_str(&format!("{cols}|{card_w}|{row_h}|{}|{}", m.max_card_h, counts.len()));
        if layout_key != self.cards_anchor.0 {
            if self.cards_anchor.0 != 0 {
                if let Some(c) = cards.iter().find(|c| c.group == self.cards_anchor.1 && !c.continued) {
                    area = area.vertical_scroll_offset(c.y);
                }
            }
            self.cards_anchor.0 = layout_key;
        }
        if self.scroll_to_selected {
            if let Some(sel) = self.selected.clone() {
                for c in &cards {
                    if let Some(r) = self.groups[c.group].1[c.row_start..c.row_end].iter().position(|&i| self.faces[i].key == sel) {
                        let y = margin + c.y + CARD_HEADER + CARD_PAD + r as f32 * row_h;
                        let cur = ctx.data(|d| d.get_temp::<f32>(egui::Id::unique("cards_off"))).unwrap_or(0.0);
                        let off = if y < cur { (margin + c.y).min(y) } else if y + row_h > cur + view_h { y + row_h - view_h } else { cur };
                        area = area.vertical_scroll_offset(off);
                        break;
                    }
                }
            }
            self.scroll_to_selected = false;
        }
        let colors = self.colors(&ctx);
        let cc = self.cell_ctx(ui, colors.card);
        let mut out = CellOut::default();
        let border = Stroke::new(self.s.card_line_width, colors.line);
        let card_fill = colors.card;
        let head_color = self.family_color_on(colors.card);
        let card_items = [
            (SetTarget::Color(ColorField::CardBg), "Card background colour…"),
            (SetTarget::CardLine, "Card line…"),
            (SetTarget::FamilyNames, "Family-name contrast…"),
            (SetTarget::EdgeRing, "Monitor halo fix…"),
        ];
        let has_last = !self.view_hist.is_empty();
        let mut card_pick: Option<Pick> = None;
        let res = area.show_viewport(ui, |ui, viewport| {
            ui.set_min_size(Vec2::new(width, total + margin * 2.0));
            let origin = ui.min_rect().min;
            for c in &cards {
                let x = margin + c.col as f32 * (card_w + gap);
                let r = Rect::from_min_size(Pos2::new(x, margin + c.y), Vec2::new(card_w, c.h));
                if r.max.y < viewport.min.y || r.min.y > viewport.max.y {
                    continue;
                }
                let rect = r.translate(origin.to_vec2());
                ui.painter().rect(rect, 4.0, card_fill, border, egui::StrokeKind::Inside);
                let card_resp = ui.interact(rect, egui::Id::unique(("card", c.group, c.col, c.row_start)), Sense::click());
                card_resp.context_menu(|ui| {
                    if let Some(p) = pick_menu(ui, &card_items, has_last) {
                        card_pick = Some(p);
                    }
                });
                let (fam, items) = (&self.groups[c.group].0, &self.groups[c.group].1);
                let title = if c.continued {
                    format!("{fam}  (continued)")
                } else {
                    format!("{fam}  ·  {}", items.len())
                };
                ui.painter().with_clip_rect(rect.shrink(4.0)).text(
                    rect.min + Vec2::new(PAD + 2.0, CARD_PAD + 3.0),
                    egui::Align2::LEFT_TOP,
                    title,
                    egui::FontId::proportional(12.5),
                    head_color,
                );
                if mark_mode {
                    let head = Rect::from_min_size(rect.min, Vec2::new(rect.width(), CARD_HEADER + CARD_PAD));
                    let hr = ui.interact(head, egui::Id::unique(("fam_head", c.group, c.col)), Sense::click());
                    if hr.hovered() {
                        ui.painter().rect_filled(head.shrink(2.0), 3.0, cc.mark_fill.gamma_multiply(0.5));
                    }
                    let hr = hr.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!(
                        "Click to mark all {} typefaces of {fam} (click again to unmark them). Ctrl+Z undoes.",
                        items.len()
                    ));
                    if hr.clicked() {
                        out.family = Some(c.group);
                    }
                }
                let rows: Vec<usize> = items[c.row_start..c.row_end].to_vec();
                for (k, fi) in rows.into_iter().enumerate() {
                    let y = r.min.y + CARD_HEADER + CARD_PAD + k as f32 * row_h;
                    if y + row_h < viewport.min.y || y > viewport.max.y {
                        continue;
                    }
                    let cell = Rect::from_min_size(Pos2::new(x + 2.0, y), Vec2::new(card_w - 4.0, row_h)).translate(origin.to_vec2());
                    self.draw_cell(ui, &cc, &mut out, fi, cell);
                }
            }
        });
        let top = res.state.clamped_offset().y;
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("cards_off"), top));
        // Remember the first family whose card reaches the top of the view.
        if let Some(c) = cards.iter().filter(|c| margin + c.y + c.h > top).min_by(|a, b| a.y.total_cmp(&b.y).then(a.col.cmp(&b.col))) {
            self.cards_anchor.1 = c.group;
        }
        if let Some(p) = card_pick {
            self.run_pick(p);
        }
        self.finish_cells(&ctx, out);
    }

    /// One equal-size card per category with a few samples each.
    fn categories_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if self.cat_cards.is_empty() {
            self.empty_message(ui);
            return;
        }
        let width = ui.available_width();
        self.last_view_w = width;
        let cols = self.columns_for(width);
        self.last_cols = cols;
        let (margin, gap) = (CARD_MARGIN, CARD_GAP);
        let card_w = ((width - margin * 2.0 - gap * (cols as f32 - 1.0)) / cols as f32).floor().max(60.0);
        let row_h = self.row_h(&ctx);
        let k = self.s.category_card_count.max(1) as usize;
        let card_h = CARD_HEADER + CARD_PAD * 2.0 + k as f32 * row_h + CARD_FOOTER;
        let rows = self.cat_cards.len().div_ceil(cols);
        let total = margin * 2.0 + rows as f32 * (card_h + gap);
        let colors = self.colors(&ctx);
        let cc = self.cell_ctx(ui, colors.card);
        let mut out = CellOut::default();
        let border = Stroke::new(self.s.card_line_width, colors.line);
        let card_fill = colors.card;
        let head_color = self.family_color_on(colors.card);
        let foot_color = ink_on(colors.card).gamma_multiply(0.8);
        let card_items = [
            (SetTarget::Color(ColorField::CardBg), "Card background colour…"),
            (SetTarget::CardLine, "Card line…"),
            (SetTarget::FamilyNames, "Category-name contrast…"),
            (SetTarget::EdgeRing, "Monitor halo fix…"),
            (SetTarget::PerCategoryCard, "Typefaces per card…"),
        ];
        let has_last = !self.view_hist.is_empty();
        let mut card_pick: Option<Pick> = None;
        let mut open: Option<String> = None;
        let cards = self.cat_cards.clone();
        let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("categories");
        if let Some(y) = self.cats_restore.take() {
            area = area.vertical_scroll_offset(y);
        }
        let res = area.show_viewport(ui, |ui, viewport| {
            ui.set_min_size(Vec2::new(width, total));
            let origin = ui.min_rect().min;
            for (i, (id, name, count, samples)) in cards.iter().enumerate() {
                let (c, r) = typorust::layout::grid_pos(i, cols);
                let local = Rect::from_min_size(Pos2::new(margin + c as f32 * (card_w + gap), margin + r as f32 * (card_h + gap)), Vec2::new(card_w, card_h));
                if local.max.y < viewport.min.y || local.min.y > viewport.max.y {
                    continue;
                }
                let rect = local.translate(origin.to_vec2());
                ui.painter().rect(rect, 4.0, card_fill, border, egui::StrokeKind::Inside);
                let card_resp = ui.interact(rect, egui::Id::unique(("catcard", i)), Sense::click());
                card_resp.context_menu(|ui| {
                    if let Some(p) = pick_menu(ui, &card_items, has_last) {
                        card_pick = Some(p);
                    }
                });
                ui.painter().with_clip_rect(rect.shrink(4.0)).text(
                    rect.min + Vec2::new(PAD + 2.0, CARD_PAD + 3.0),
                    egui::Align2::LEFT_TOP,
                    format!("{name}  ·  {count}"),
                    egui::FontId::proportional(12.5),
                    head_color,
                );
                for (j, &fi) in samples.iter().enumerate() {
                    let cell = Rect::from_min_size(Pos2::new(rect.min.x + 2.0, rect.min.y + CARD_HEADER + CARD_PAD + j as f32 * row_h), Vec2::new(card_w - 4.0, row_h));
                    self.draw_cell(ui, &cc, &mut out, fi, cell);
                }
                let foot = Rect::from_min_size(Pos2::new(rect.min.x + PAD, rect.max.y - CARD_FOOTER - 2.0), Vec2::new(card_w - PAD * 2.0, CARD_FOOTER - 2.0));
                let others = count.saturating_sub(samples.len());
                if others > 0 {
                    let b = ui.put(foot, egui::Button::new(egui::RichText::new(format!("See other {others} →")).color(foot_color)).frame(false));
                    if b.on_hover_text("Show the whole category as cards. Backspace brings you back here.").clicked() {
                        open = Some(id.clone());
                    }
                }
            }
        });
        let off = res.state.clamped_offset().y;
        if let Some(p) = card_pick {
            self.run_pick(p);
        }
        if let Some(id) = open {
            self.back = Some((self.s.category.clone(), off));
            self.s.category = id;
            self.s.view = "cards".into();
            self.dirty = true;
        }
        self.finish_cells(&ctx, out);
    }

    fn run_menu(&mut self, ctx: &egui::Context, k: FaceKey, a: MenuAction) {
        let Some(f) = self.faces.iter().find(|f| f.key == k).cloned() else { return };
        match a {
            MenuAction::Details => self.details = Some(k),
            MenuAction::Reveal => reveal(f.path()),
            MenuAction::CopyName => ctx.copy_text(f.meta.display_name()),
            MenuAction::CopyFamily => ctx.copy_text(f.meta.family.clone()),
            MenuAction::Assign(c) => self.set_manual(&k, Some(&c)),
            MenuAction::ClearManual => self.set_manual(&k, None),
            MenuAction::Reclassify => self.start_batch(ctx, vec![k], true),
            MenuAction::ToggleMark => self.toggle_mark(&k),
            MenuAction::Glyphs => self.open_glyphs(&k),
            MenuAction::View(v) => self.view_action(v),
            MenuAction::Setting(t) => self.go_setting(t),
        }
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        let typing = ctx.egui_wants_keyboard_input();
        if let Some(target) = self.capturing_shortcut {
            // Record the next key press (with modifiers) as the chosen shortcut.
            let mut got: Option<Option<Shortcut>> = None;
            ctx.input_mut(|i| {
                i.events.retain(|e| match e {
                    egui::Event::Key { key, physical_key, pressed: true, modifiers, .. }
                        if got.is_none() && !is_modifier(*key) && !physical_key.is_some_and(is_modifier) =>
                    {
                        got = Some(if *key == Key::Escape {
                            None
                        } else {
                            Some(Shortcut { ctrl: modifiers.ctrl, shift: modifiers.shift, alt: modifiers.alt, key: physical_key.unwrap_or(*key) })
                        });
                        false
                    }
                    _ => true,
                })
            });
            if let Some(r) = got {
                if let Some(sc) = r {
                    if target == 0 {
                        self.s.hide_names_shortcut = sc.to_setting();
                    } else {
                        self.s.view_shortcuts[target - 1] = sc.to_setting();
                    }
                }
                self.capturing_shortcut = None;
            }
            return;
        }
        if let Some(sc) = Shortcut::parse(&self.s.hide_names_shortcut) {
            // Shortcuts without Ctrl/Alt would collide with typing.
            if (sc.ctrl || sc.alt || !typing) && take_keys(ctx, |k, p, m| sc.matches(k, p, m)) % 2 == 1 {
                self.s.names_hidden = !self.s.names_hidden;
            }
        }
        for (i, (id, _)) in typorust::settings::VIEWS.iter().enumerate() {
            if let Some(sc) = Shortcut::parse(&self.s.view_shortcuts[i]) {
                if (sc.ctrl || sc.alt || !typing) && take_keys(ctx, |k, p, m| sc.matches(k, p, m)) > 0 {
                    if *id == "categories" && self.back.is_some() {
                        self.go_back();
                    } else {
                        self.s.view = id.to_string();
                        self.scroll_to_selected = true;
                    }
                }
            }
        }
        if !typing && self.back.is_some() && take_keys(ctx, |k, _, m| k == Key::Backspace && !m.ctrl && !m.alt) > 0 {
            self.go_back();
        }
        if !typing {
            // - / = : specimen size; Shift+- / Shift+= : columns.
            let is = |k: Key, p: Option<Key>, want: Key| p.map_or(k == want, |p| p == want);
            let plain = |m: egui::Modifiers| !m.ctrl && !m.alt && !m.command;
            let smaller = take_keys(ctx, |k, p, m| plain(m) && !m.shift && is(k, p, Key::Minus));
            let larger = take_keys(ctx, |k, p, m| plain(m) && !m.shift && is(k, p, Key::Equals));
            let fewer = take_keys(ctx, |k, p, m| plain(m) && m.shift && is(k, p, Key::Minus));
            let more = take_keys(ctx, |k, p, m| plain(m) && m.shift && is(k, p, Key::Equals));
            if smaller + larger > 0 {
                self.s.preview_px = (self.s.preview_px + 2.0 * (larger as f32 - smaller as f32)).clamp(8.0, 160.0);
            }
            if fewer + more > 0 {
                let cur = if self.s.columns == 0 { self.last_cols } else { self.s.columns as usize } as i32;
                self.s.columns = (cur + more as i32 - fewer as i32).clamp(1, 8) as u8;
            }
        }
        let (ctrl_f, esc) = ctx.input_mut(|i| (i.consume_key(egui::Modifiers::COMMAND, Key::F), i.key_pressed(Key::Escape)));
        if ctrl_f {
            self.focus_search = true;
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::G)) {
            if let Some(k) = self.selected.clone() {
                self.open_glyphs(&k);
            }
        }
        if esc {
            if self.glyph_view.is_some() {
                self.glyph_view = None;
            } else if self.details.is_some() {
                self.details = None;
            } else if self.settings_open {
                self.settings_open = false;
            }
        }
        if !typing && self.temp.is_none() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::Z)) {
            if self.auto_undo.is_some() {
                self.undo_auto();
            } else {
                self.view_action(ViewAct::Last);
            }
        }
        if !typing && self.temp.is_some() {
            let (z, y) = ctx.input_mut(|i| {
                let redo = i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, Key::Z) || i.consume_key(egui::Modifiers::COMMAND, Key::Y);
                (i.consume_key(egui::Modifiers::COMMAND, Key::Z), redo)
            });
            if z {
                self.undo_marks(false);
            }
            if y {
                self.undo_marks(true);
            }
        }
        // Folders or zips dropped on the window open a temporary view.
        let dropped: Option<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().next().map(|f| f.path().to_path_buf()));
        if let Some(p) = dropped {
            self.open_temp(&p);
        }
        if typing || self.visible.is_empty() {
            return;
        }
        // Order of keyboard navigation and how far each arrow moves.
        let (order, starts): (Vec<usize>, Vec<usize>) = match self.s.view.as_str() {
            "cards" => {
                let mut o = Vec::new();
                let mut st = Vec::new();
                for g in &self.groups {
                    st.push(o.len());
                    o.extend(g.1.iter().copied());
                }
                (o, st)
            }
            "categories" => (self.cat_cards.iter().flat_map(|c| c.3.iter().copied()).collect(), Vec::new()),
            _ => (self.visible.clone(), Vec::new()),
        };
        if order.is_empty() {
            return;
        }
        let cards = self.s.view == "cards";
        let cols = if self.s.view == "list" { self.last_cols.max(1) as isize } else { 1 };
        let n = order.len() as isize;
        let cur = self
            .selected
            .as_ref()
            .and_then(|k| order.iter().position(|&i| &self.faces[i].key == k))
            .map(|p| p as isize);
        // Cards: Left/Right jump to the previous/next font family.
        let fam_jump = |dir: isize| -> Option<isize> {
            let c = cur? as usize;
            let g = starts.iter().rposition(|&s| s <= c)?;
            let t = if dir > 0 { starts.get(g + 1).copied()? } else if starts[g] < c { starts[g] } else { *starts.get(g.checked_sub(1)?)? };
            Some(t as isize - c as isize)
        };
        let page = cols * 6;
        let mut delta: Option<isize> = None;
        let mut abs: Option<isize> = None;
        ctx.input(|i| {
            if i.key_pressed(Key::ArrowRight) { delta = if cards { fam_jump(1) } else { Some(1) } }
            if i.key_pressed(Key::ArrowLeft) { delta = if cards { fam_jump(-1) } else { Some(-1) } }
            if i.key_pressed(Key::ArrowDown) { delta = Some(cols) }
            if i.key_pressed(Key::ArrowUp) { delta = Some(-cols) }
            if i.key_pressed(Key::PageDown) { delta = Some(page) }
            if i.key_pressed(Key::PageUp) { delta = Some(-page) }
            if i.key_pressed(Key::Home) { abs = Some(0) }
            if i.key_pressed(Key::End) { abs = Some(n - 1) }
        });
        let target = match (abs, delta, cur) {
            (Some(a), _, _) => Some(a),
            (None, Some(d), Some(c)) => Some((c + d).clamp(0, n - 1)),
            (None, Some(_), None) => Some(0),
            _ => None,
        };
        if let Some(t) = target {
            self.selected = Some(self.faces[order[t as usize]].key.clone());
            self.scroll_to_selected = true;
        }
        let (enter, copy, space) = ctx.input_mut(|i| {
            (i.key_pressed(Key::Enter), i.consume_key(egui::Modifiers::COMMAND, Key::C), i.key_pressed(Key::Space))
        });
        if let Some(k) = self.selected.clone() {
            if enter {
                self.details = Some(k.clone());
            }
            if space && self.temp.is_some() {
                self.toggle_mark(&k);
            }
            if copy {
                if let Some(f) = self.faces.iter().find(|f| f.key == k) {
                    ctx.copy_text(f.meta.display_name());
                }
            }
        }
    }

    // ------------------------------------------------------------ dialogs

    // ------------------------------------------------------------ views

    fn snap(&self) -> ViewSnap {
        ViewSnap {
            view: self.s.view.clone(),
            columns: self.s.columns,
            px: self.s.preview_px,
            category: self.s.category.clone(),
            sort: self.s.sort,
            names_hidden: self.s.names_hidden,
            theme: self.s.theme,
            colors_light: self.s.colors_light,
            colors_dark: self.s.colors_dark,
            card_line_width: self.s.card_line_width,
            label_contrast: self.s.label_contrast,
            family_contrast: self.s.family_contrast,
            category_card_count: self.s.category_card_count,
            show_separators: self.s.show_separators,
            system_in_views: self.s.system_in_views,
            text: None,
        }
    }

    fn apply_snap(&mut self, v: ViewSnap) {
        self.s.view = v.view;
        self.s.columns = v.columns;
        self.s.preview_px = v.px;
        self.s.category = v.category;
        self.s.sort = v.sort;
        self.s.names_hidden = v.names_hidden;
        self.s.theme = v.theme;
        self.s.colors_light = v.colors_light;
        self.s.colors_dark = v.colors_dark;
        self.s.card_line_width = v.card_line_width;
        self.s.label_contrast = v.label_contrast;
        self.s.family_contrast = v.family_contrast;
        self.s.category_card_count = v.category_card_count;
        self.s.show_separators = v.show_separators;
        if self.s.system_in_views != v.system_in_views {
            self.s.system_in_views = v.system_in_views;
            self.dirty = true;
        }
        if let Some(t) = v.text {
            self.s.preview_text = t;
        }
        self.editing_color_reset();
        self.back = None;
        self.dirty = true;
        self.scroll_to_selected = true;
    }

    /// Remember the view before each change. Size and column changes count
    /// once they have settled for a second, so dragging is one step.
    fn track_view(&mut self, ctx: &egui::Context) {
        let now = self.snap();
        let Some(cur) = &self.view_cur else {
            self.view_cur = Some(now);
            return;
        };
        if cur.same(&now) {
            self.view_changing = None;
            return;
        }
        let discrete = cur.view != now.view || cur.category != now.category || cur.sort != now.sort || cur.names_hidden != now.names_hidden || cur.theme != now.theme;
        let since = *self.view_changing.get_or_insert_with(std::time::Instant::now);
        if discrete || since.elapsed() >= std::time::Duration::from_secs(1) {
            let old = self.view_cur.replace(now).unwrap();
            self.view_hist.push(old);
            if self.view_hist.len() > 50 {
                self.view_hist.remove(0);
            }
            self.view_changing = None;
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(1050));
        }
    }

    fn view_action(&mut self, a: ViewAct) {
        match a {
            ViewAct::Last => {
                if let Some(v) = self.view_hist.pop() {
                    self.view_cur = Some(v.clone());
                    self.view_changing = None;
                    self.apply_snap(v);
                }
            }
            ViewAct::Default => {
                // Everything that shapes the look goes back to its default;
                // Reset to last view brings all of it (and the text) back.
                let mut before = self.snap();
                before.text = Some(self.s.preview_text.clone());
                self.view_hist.push(before);
                let d = Settings::default();
                self.apply_snap(ViewSnap {
                    view: d.view,
                    columns: d.columns,
                    px: d.preview_px,
                    category: d.category,
                    sort: d.sort,
                    names_hidden: d.names_hidden,
                    theme: d.theme,
                    colors_light: d.colors_light,
                    colors_dark: d.colors_dark,
                    card_line_width: d.card_line_width,
                    label_contrast: d.label_contrast,
                    family_contrast: d.family_contrast,
                    category_card_count: d.category_card_count,
                    show_separators: d.show_separators,
                    system_in_views: d.system_in_views,
                    text: Some(self.s.default_preview_text()),
                });
                self.view_cur = Some(self.snap());
                self.view_changing = None;
                self.auto_undo = None;
            }
        }
    }

    /// Right-click menu for empty space (toolbar, bars, page background):
    /// the settings of that element, then the view resets.
    fn bg_menu(&mut self, resp: &egui::Response, items: &[(SetTarget, &str)]) {
        let has_last = !self.view_hist.is_empty();
        let mut act = None;
        resp.context_menu(|ui| act = pick_menu(ui, items, has_last));
        if let Some(a) = act {
            self.run_pick(a);
        }
    }

    fn run_pick(&mut self, p: Pick) {
        match p {
            Pick::Set(t) => self.go_setting(t),
            Pick::View(v) => self.view_action(v),
        }
    }

    /// The colour wheel re-reads its colour after colours change from outside.
    fn editing_color_reset(&mut self) {
        self.wheel_state = None;
    }

    /// Open Settings at one option and highlight it.
    fn go_setting(&mut self, t: SetTarget) {
        self.settings_open = true;
        self.settings_focus = Some(t);
        self.focus_scroll = true;
        match t {
            SetTarget::Color(f) => {
                self.editing_color = Some(f);
                self.wheel_state = None;
            }
            SetTarget::CardLine => {
                self.editing_color = Some(ColorField::CardLine);
                self.wheel_state = None;
            }
            _ => {}
        }
    }

    /// Settings of the page background for the current view.
    fn page_items(&self) -> Vec<(SetTarget, &'static str)> {
        let mut v = vec![(SetTarget::Color(ColorField::PageBg), "Page background colour…"), (SetTarget::Order, "Order of fonts…")];
        if self.s.view == "list" {
            v.push((SetTarget::Separators, "Row separators…"));
        }
        v.push((SetTarget::Theme, "Theme (light / dark)…"));
        v
    }

    /// End of a highlightable block in Settings: outline it when it is the
    /// option chosen from a right-click menu, and scroll to it once.
    fn hl_end(&mut self, ui: &egui::Ui, start: (egui::layers::ShapeIdx, f32), targets: &[SetTarget]) {
        let Some(t) = self.settings_focus else { return };
        if !targets.contains(&t) {
            return;
        }
        let bottom = (ui.cursor().min.y - ui.spacing().item_spacing.y).max(start.1 + 4.0);
        let r = Rect::from_x_y_ranges(ui.max_rect().x_range(), start.1..=bottom).expand(4.0);
        let v = ui.visuals();
        ui.painter().set(start.0, egui::Shape::rect_filled(r, 4.0, v.selection.bg_fill.gamma_multiply(0.3)));
        ui.painter().rect_stroke(r, 4.0, Stroke::new(2.0, v.selection.stroke.color), egui::StrokeKind::Outside);
        if self.focus_scroll {
            ui.scroll_to_rect(r, Some(egui::Align::Center));
            self.focus_scroll = false;
        }
    }

    /// Open this Settings section if a right-click jump points into it.
    fn force_open(&self, targets: &[SetTarget]) -> Option<bool> {
        (self.focus_scroll && self.settings_focus.is_some_and(|t| targets.contains(&t))).then_some(true)
    }

    /// Right-click menu of the preview box: pick a preview text.
    fn preview_menu(&mut self, resp: &egui::Response) {
        let (mut go, mut reset) = (false, false);
        resp.context_menu(|ui| {
            ui.weak("Preview text");
            let def = self.s.default_preview;
            let mut pick = None;
            for (i, t) in self.s.preview_texts.iter().enumerate() {
                let mut label: String = t.replace('\n', " / ").chars().take(60).collect();
                if t.chars().count() > 60 {
                    label.push('…');
                }
                if i == def {
                    label.push_str("   (default)");
                }
                if ui.selectable_label(self.s.preview_text == *t, label).clicked() {
                    pick = Some(t.clone());
                }
            }
            ui.separator();
            if ui.button("Reset to default text").clicked() {
                pick = Some(self.s.default_preview_text());
            }
            let cur = self.s.preview_text.trim().to_string();
            if ui
                .add_enabled(!cur.is_empty() && !self.s.preview_texts.contains(&cur), egui::Button::new("+ Add this text to the list"))
                .clicked()
            {
                self.s.preview_texts.push(cur);
                ui.close();
            }
            if ui.button("Preview texts in Settings…").clicked() {
                go = true;
                ui.close();
            }
            ui.separator();
            if ui.button("Reset to default view").on_hover_text(DEFAULT_VIEW_HINT).clicked() {
                reset = true;
                ui.close();
            }
            if let Some(t) = pick {
                self.s.preview_text = t;
                ui.close();
            }
        });
        if go {
            self.go_setting(SetTarget::PreviewTexts);
        }
        if reset {
            self.view_action(ViewAct::Default);
        }
    }

    /// Preview text in effect (the default when the box is empty).
    fn preview_eff(&self) -> String {
        if self.s.preview_text.trim().is_empty() {
            self.s.default_preview_text()
        } else {
            self.s.preview_text.clone()
        }
    }

    fn preview_lines(&self) -> f32 {
        (self.preview_eff().matches('\n').count() + 1) as f32
    }

    /// Width one specimen line gets with `cols` columns in the current view.
    fn text_w_for(&self, cols: usize) -> f32 {
        let w = self.last_view_w;
        let c = cols as f32;
        match self.s.view.as_str() {
            "cards" | "categories" => ((w - CARD_MARGIN * 2.0 - CARD_GAP * (c - 1.0)) / c).floor().max(60.0) - 4.0 - PAD * 2.0,
            _ => (w / c).floor() - PAD * 2.0,
        }
    }

    /// # button: add or remove 0123456789 at the end of the preview text.
    fn toggle_digits(&mut self) {
        let d = typorust::settings::DIGITS;
        let t = self.preview_eff();
        let trimmed = t.trim_end();
        self.s.preview_text = match trimmed.strip_suffix(d) {
            Some(rest) => rest.trim_end().to_string(),
            None if trimmed.is_empty() || trimmed.ends_with(char::is_whitespace) => format!("{trimmed}{d}"),
            None => format!("{trimmed} {d}"),
        };
        if self.s.preview_text.trim().is_empty() {
            self.s.preview_text = self.s.default_preview_text();
        }
    }

    /// Choose columns and size together: as many columns as possible while
    /// the preview text, at a readable size for this window, still fits one
    /// column for 9 in 10 of the typefaces shown.
    fn auto_size(&mut self) {
        if self.last_view_w < 100.0 {
            return;
        }
        let text = self.preview_eff();
        let order = self.display_order();
        let mut ws: Vec<f32> = Vec::new();
        for &i in order.iter().take(120) {
            let f = &self.faces[i];
            let (path, fi, coords) = (f.path().to_path_buf(), f.key.face_index, f.meta.coords.clone());
            if let Some(d) = self.store.get(&path) {
                if let Some(w) = typorust::render::text_em_width(&d, fi, &coords, &text) {
                    ws.push(w);
                }
            }
        }
        if ws.is_empty() {
            return;
        }
        ws.sort_by(|a, b| a.total_cmp(b));
        // Size for 9 in 10 typefaces; the readable minimum and the maximum
        // grow with the window (about 27 / 74 px on a 1920-point-wide view).
        let em = ws[(ws.len() * 9 / 10).min(ws.len() - 1)];
        let view_w = self.last_view_w;
        let min_px = (view_w / 72.0).clamp(16.0, 44.0);
        let max_px = (view_w / 26.0).clamp(40.0, 100.0);
        let fit = |cols: usize| ((self.text_w_for(cols) - 4.0) / em).floor();
        let (cols, px) = (1..=8usize)
            .rev()
            .find(|&c| fit(c) >= min_px)
            .map(|c| (c, fit(c).min(max_px)))
            .unwrap_or((1, fit(1).clamp(8.0, 160.0)));
        if px == self.s.preview_px && cols == self.s.columns as usize {
            return;
        }
        let before = self.s.preview_px;
        // Record the old view now, so Undo / Reset to last view returns to it.
        if let Some(cur) = self.view_cur.take() {
            self.view_hist.push(cur);
        }
        self.s.preview_px = px;
        self.s.columns = cols as u8;
        self.view_cur = Some(self.snap());
        self.view_changing = None;
        self.auto_undo = Some((before, px));
        self.scroll_to_selected = true;
    }

    fn undo_auto(&mut self) {
        if let Some((before, _)) = self.auto_undo.take() {
            self.view_action(ViewAct::Last);
            self.s.preview_px = before;
            self.view_cur = Some(self.snap());
        }
    }

    // ------------------------------------------------------------ glyphs

    fn open_glyphs(&mut self, k: &FaceKey) {
        let Some(f) = self.faces.iter().find(|f| &f.key == k).cloned() else { return };
        let Some(data) = self.store.get(f.path()) else {
            self.status = format!("Cannot read {}", f.path().display());
            return;
        };
        let set = typorust::glyphs::designed(&data, f.key.face_index, &f.meta.coords);
        let show_other = set.english.is_empty();
        let mut title = f.meta.display_name();
        if title.trim().is_empty() {
            let p = f.path().display().to_string();
            title = p.rsplit(|c| c == '/' || c == '\\' || tempview::ZIP_SEP.contains(c)).next().unwrap_or(&p).to_string();
        }
        self.glyph_view = Some(GlyphView {
            title,
            face_index: f.key.face_index,
            data,
            coords: f.meta.coords.clone(),
            set,
            scripts: f.meta.scripts.clone(),
            show_other,
            cell: 64.0,
            tex: HashMap::new(),
            scale: swash::scale::ScaleContext::new(),
        });
    }

    fn glyph_window(&mut self, ctx: &egui::Context) {
        let ring = self.s.edge_ring;
        let Some(gv) = &mut self.glyph_view else { return };
        let mut open = true;
        let screen = ctx.content_rect();
        egui::Window::new(format!("Glyphs — {}", gv.title))
            .id(egui::Id::unique("glyphs"))
            .open(&mut open)
            .default_size([(screen.width() * 0.6).max(640.0), (screen.height() * 0.75).max(480.0)])
            .resizable(true)
            .collapsible(false)
            .show(ctx, |ui| {
                let n_other = gv.set.other.len() + gv.set.unmapped.len();
                ui.horizontal(|ui| {
                    ui.label(format!("{} English glyphs", gv.set.english.len()));
                    if n_other > 0 {
                        let scripts: Vec<&String> = gv.scripts.iter().filter(|s| s.as_str() != "Latin").collect();
                        let label = if scripts.is_empty() {
                            format!("Other languages detected ({n_other})")
                        } else {
                            format!("Other languages detected: {} ({n_other})", scripts.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "))
                        };
                        ui.toggle_value(&mut gv.show_other, label)
                            .on_hover_text("Also show characters for other languages, symbols, and glyphs without a character of their own (alternates, ligatures)");
                    }
                    ui.separator();
                    ui.label("Size");
                    ui.add(egui::Slider::new(&mut gv.cell, 32.0..=200.0).show_value(false));
                });
                ui.weak("Only glyphs the typeface really draws are shown. Click a glyph to copy its character.");
                ui.separator();
                let show_other = gv.show_other || gv.set.english.is_empty();
                let mut sections: Vec<(&str, &[typorust::glyphs::Glyph])> = Vec::new();
                if !gv.set.english.is_empty() {
                    sections.push(("English", &gv.set.english));
                }
                if show_other {
                    if !gv.set.other.is_empty() {
                        sections.push(("Other languages and symbols", &gv.set.other));
                    }
                    if !gv.set.unmapped.is_empty() {
                        sections.push(("Alternates and ligatures (no character of their own)", &gv.set.unmapped));
                    }
                }
                let cell = gv.cell;
                let gap = 4.0;
                let label_h = 14.0;
                let row_h = cell + label_h + gap;
                let cols = ((ui.available_width() + gap) / (cell + gap)).floor().max(1.0) as usize;
                // Rows: a header row per section, then glyph rows.
                enum Row<'a> {
                    Head(&'a str, usize),
                    Cells(&'a [typorust::glyphs::Glyph]),
                }
                let mut rows: Vec<Row> = Vec::new();
                for (name, list) in &sections {
                    rows.push(Row::Head(name, list.len()));
                    for chunk in list.chunks(cols) {
                        rows.push(Row::Cells(chunk));
                    }
                }
                if rows.is_empty() {
                    ui.weak("This typeface has no drawable glyphs.");
                    return;
                }
                let ppp = ui.ctx().pixels_per_point();
                let cell_phys = (cell * ppp).round() as u32;
                let ink = ui.visuals().strong_text_color();
                let cell_bg = ui.visuals().extreme_bg_color;
                let weak = ui.visuals().weak_text_color();
                let hover = ui.visuals().selection.stroke.color;
                let mut budget = 120usize;
                let mut pending = false;
                let mut copy: Option<char> = None;
                let tex = &mut gv.tex;
                let scale = &mut gv.scale;
                let data = gv.data.clone();
                let (fi, coords) = (gv.face_index, gv.coords.clone());
                egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row_h, rows.len(), |ui, range| {
                    for r in range {
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h), Sense::hover());
                        match &rows[r] {
                            Row::Head(name, n) => {
                                ui.painter().hline(rect.x_range(), rect.center().y + 14.0, Stroke::new(1.0, weak.gamma_multiply(0.4)));
                                ui.painter().text(
                                    Pos2::new(rect.left(), rect.center().y + 10.0),
                                    egui::Align2::LEFT_BOTTOM,
                                    format!("{name}  ({n})"),
                                    egui::FontId::proportional(15.0),
                                    ink,
                                );
                            }
                            Row::Cells(list) => {
                                for (c, g) in list.iter().enumerate() {
                                    let cr = Rect::from_min_size(Pos2::new(rect.left() + c as f32 * (cell + gap), rect.top()), Vec2::new(cell, cell + label_h));
                                    let resp = ui.interact(cr, egui::Id::unique(("glyph", g.id, g.ch)), Sense::click());
                                    let gr = Rect::from_min_size(cr.min, Vec2::splat(cell));
                                    ui.painter().rect_filled(gr, 3.0, cell_bg);
                                    if resp.hovered() {
                                        ui.painter().rect_stroke(gr, 3.0, Stroke::new(1.5, hover), egui::StrokeKind::Inside);
                                    }
                                    let key = (g.id, cell_phys);
                                    if !tex.contains_key(&key) && budget > 0 {
                                        budget -= 1;
                                        let img = typorust::glyphs::draw(scale, &data, fi, &coords, g.id, cell_phys as usize);
                                        let (size, alpha) = match img {
                                            Some(i) => (i.size, i.alpha),
                                            None => (1, vec![0]),
                                        };
                                        let lut = typorust::render::edge_lut([cell_bg.r(), cell_bg.g(), cell_bg.b()], [ink.r(), ink.g(), ink.b()]);
                                        let mut rgba: Vec<u8> = alpha.iter().flat_map(|&a| [255, 255, 255, lut[a as usize]]).collect();
                                        typorust::render::edge_ring(&mut rgba, size, size, ring);
                                        let t = ui.ctx().load_texture(format!("glyph{}:{}", g.id, cell_phys), egui::ColorImage::from_rgba_unmultiplied([size, size], &rgba), egui::TextureOptions::LINEAR);
                                        tex.insert(key, t);
                                    }
                                    match tex.get(&key) {
                                        Some(t) => {
                                            ui.painter().image(t.id(), gr, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), ink);
                                        }
                                        None => pending = true,
                                    }
                                    let label = match g.ch {
                                        Some(ch) => format!("{:04X}", ch as u32),
                                        None => format!("#{}", g.id),
                                    };
                                    ui.painter().text(Pos2::new(cr.center().x, cr.bottom()), egui::Align2::CENTER_BOTTOM, label, egui::FontId::proportional(10.0), weak);
                                    let tip = match g.ch {
                                        Some(ch) => format!("{ch}   U+{:04X}   glyph {}\nClick to copy", ch as u32, g.id),
                                        None => format!("glyph {} (no character of its own)", g.id),
                                    };
                                    let resp = resp.on_hover_text(tip);
                                    if resp.clicked() {
                                        copy = g.ch;
                                    }
                                }
                            }
                        }
                    }
                });
                if pending {
                    ui.ctx().request_repaint();
                }
                if let Some(ch) = copy {
                    ui.ctx().copy_text(ch.to_string());
                }
                if tex.len() > 4000 {
                    tex.retain(|k, _| k.1 == cell_phys);
                }
            });
        if !open {
            self.glyph_view = None;
        }
    }

    fn details_window(&mut self, ctx: &egui::Context) {
        let Some(k) = self.details.clone() else { return };
        let Some(f) = self.faces.iter().find(|f| f.key == k).cloned() else {
            self.details = None;
            return;
        };
        let mut open = true;
        let (cat, src) = self.effective(&f);
        let tags = self.tags(&f);
        let mut open_glyphs = false;
        egui::Window::new(f.meta.display_name())
            .id(egui::Id::unique("details"))
            .open(&mut open)
            .default_width(640.0)
            .resizable(true)
            .collapsible(false)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().max_height(640.0).show(ui, |ui| {
                    egui::Grid::new("meta").num_columns(2).spacing([12.0, 3.0]).striped(true).show(ui, |ui| {
                        let m = &f.meta;
                        let row = |ui: &mut egui::Ui, k: &str, v: String| {
                            ui.weak(k);
                            ui.add(egui::Label::new(v).wrap());
                            ui.end_row();
                        };
                        row(ui, "Font family", m.family.clone());
                        row(ui, "Style", m.subfamily.clone());
                        row(ui, "Full name", m.full_name.clone());
                        row(ui, "PostScript", m.postscript.clone());
                        row(ui, "Category", format!("{} (from {src})", self.cat_name(&cat)));
                        row(ui, "Tags", if tags.is_empty() { "—".into() } else { tags.join(", ") });
                        row(ui, "From metadata", format!("{} — {}", self.cat_name(&f.rule_cat), f.rule_reason));
                        if let Some(ai) = &f.ai {
                            row(ui, "AI result", format!(
                                "{} · tags: {} · model confidence {:.0}% · {} · {}",
                                if ai.status == "ok" || ai.status == "rejected" { self.cat_name(&ai.category) } else { ai.status.clone() },
                                if ai.tags.is_empty() { "—".into() } else { ai.tags.join(", ") },
                                ai.confidence * 100.0,
                                self.ai_status_text(&f),
                                ai.model
                            ));
                            if !ai.reason.is_empty() {
                                row(ui, "Model saw", ai.reason.clone());
                            }
                        }
                        row(ui, "Origin", format!("{} — {}", f.origin.label(), f.origin_evidence));
                        row(ui, "Weight / width", format!("{} / {:.0}%{}", m.weight, m.width, if m.italic { " · italic" } else { "" }));
                        row(ui, "Variable font", if m.is_variable { format!("yes (named style {})", m.instance + 1) } else { "no".into() });
                        row(ui, "Glyphs / characters", format!("{} / {}", m.glyph_count, m.cp_count));
                        row(ui, "Latin coverage", format!("{:.0}%", m.latin_coverage * 100.0));
                        row(ui, "Scripts", m.scripts.join(", "));
                        row(ui, "Monospace", format!("{}", m.is_monospace));
                        row(ui, "Symbol cmap / private-use", format!("{} / {:.0}%", m.symbol_cmap, m.pua_fraction * 100.0));
                        row(ui, "PANOSE", format!("{:?}", m.panose));
                        row(ui, "OS/2 family class", format!("{} / {}", m.family_class >> 8, m.family_class & 0xFF));
                        let is_coll = f.paths[0].to_string_lossy().to_lowercase().ends_with(".ttc") || f.paths[0].to_string_lossy().to_lowercase().ends_with(".otc");
                        row(ui, "Position in collection file", if is_coll { format!("font {} of the collection", m.face_index + 1) } else { "single-font file".into() });
                        row(ui, "Content hash", f.key.hash.clone());
                        row(ui, "Files", f.paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n"));
                        row(ui, "Manufacturer", m.manufacturer.clone());
                        row(ui, "Copyright", m.copyright.clone());
                    });
                    ui.horizontal(|ui| {
                        if ui.button("Reveal file").clicked() {
                            reveal(f.path());
                        }
                        if ui.button("Copy name").clicked() {
                            ctx.copy_text(f.meta.display_name());
                        }
                        if ui.button("Glyphs…").on_hover_text("Alt+click a specimen, or Ctrl+G").clicked() {
                            open_glyphs = true;
                        }
                    });
                });
            });
        if !open {
            self.details = None;
        }
        if open_glyphs {
            self.open_glyphs(&k);
        }
    }

    fn ai_status_text(&self, f: &Face) -> String {
        let Some(ai) = &f.ai else { return String::new() };
        match ai.status.as_str() {
            "rejected" => "rejected by you (not used)".into(),
            "error" => format!("failed: {}", ai.reason),
            "invalid" => "unusable answer".into(),
            _ if f.manual.is_some() => {
                if self.resolve(f.manual.as_ref().unwrap()) == self.resolve(&ai.category) {
                    "accepted by you".into()
                } else {
                    "not used — your manual choice wins".into()
                }
            }
            _ if classify::is_deterministic(&f.rule_cat) => format!("not used — {} is decided from font metadata", self.cat_name(&f.rule_cat)),
            _ if self.ai_applied(f) => "applied automatically".into(),
            _ if !self.s.vision.auto_apply => "suggestion only (auto-apply is off)".into(),
            _ => format!("suggestion only (below {:.0}%)", self.s.vision.threshold * 100.0),
        }
    }

    fn eligible(f: &Face) -> bool {
        f.manual.is_none() && !classify::is_deterministic(&f.rule_cat)
    }

    fn start_batch(&mut self, ctx: &egui::Context, keys: Vec<FaceKey>, force: bool) {
        if self.temp.is_some() {
            self.vision.progress = "Close the temporary view first; classification works on your library.".into();
            return;
        }
        if self.vision.job_rx.is_some() {
            self.vision.progress = "A batch is already running.".into();
            return;
        }
        let provider = match vision::make_provider(&self.s.vision) {
            Ok(p) => p,
            Err(e) => {
                self.vision.progress = format!("Cannot start: {e}");
                self.settings_open = true;
                return;
            }
        };
        let items: Vec<JobItem> = keys
            .iter()
            .filter_map(|k| self.faces.iter().find(|f| &f.key == k))
            .filter(|f| f.manual.is_none() || force)
            .map(|f| JobItem {
                key: f.key.clone(),
                path: f.path().to_path_buf(),
                coords: f.meta.coords.clone(),
                sample: f.meta.sample.clone(),
                latin_ok: f.meta.latin_coverage >= 0.9,
            })
            .collect();
        let (tx, rx) = channel();
        let ctrl = Arc::new(JobControl::default());
        let c2 = ctrl.clone();
        let db_path = self.db_path.clone();
        let ctx2 = ctx.clone();
        let n = items.len();
        std::thread::spawn(move || {
            vision::run_batch(&db_path, provider.as_ref(), &items, force, &c2, &tx, &|| ctx2.request_repaint());
        });
        self.vision.job_rx = Some(rx);
        self.vision.ctrl = Some(ctrl);
        self.vision.batch_started = db::now() - 1;
        self.vision.results_filter = ResultsFilter::LastBatch;
        self.vision.progress = format!("Started: {n} typefaces");
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let mut open = true;
        let screen = ctx.content_rect();
        egui::Window::new("Settings")
            .open(&mut open)
            .default_size([(screen.width() * 0.7).max(900.0), (screen.height() * 0.85).max(600.0)])
            .default_pos(screen.center() - Vec2::new((screen.width() * 0.35).max(450.0), screen.height() * 0.43))
            .resizable(true)
            .collapsible(false)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    self.settings_display(ui, ctx);
                    self.settings_colors(ui, ctx);
                    self.settings_keys(ui);
                    self.settings_folders(ui, ctx);
                    self.settings_categories(ui);
                    self.settings_vision(ui, ctx);
                    ui.collapsing("About / diagnostics", |ui| {
                        ui.label(format!("Data folder: {}", typorust::settings::data_dir().display()));
                        ui.label(format!("{} typefaces in your library · {}", self.library().len(), self.perf));
                        ui.label(&self.status);
                        ui.label("Browsing is read-only. The only action that changes Windows is \"Install marked\" in a temporary view, and it always asks first.");
                    });
                });
            });
        if !open {
            self.settings_open = false;
        }
        if !self.settings_open {
            self.settings_focus = None;
            self.focus_scroll = false;
        }
    }

    fn settings_display(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let force = self.force_open(&[SetTarget::Theme, SetTarget::Order, SetTarget::FontNames, SetTarget::FamilyNames, SetTarget::EdgeRing, SetTarget::PreviewTexts, SetTarget::PerCategoryCard, SetTarget::Separators]);
        egui::CollapsingHeader::new("Display").default_open(true).open(force).show(ui, |ui| {
            let h = hl_begin(ui);
            ui.horizontal(|ui| {
                ui.label("Theme");
                let before = self.s.theme;
                ui.selectable_value(&mut self.s.theme, Theme::System, "System");
                ui.selectable_value(&mut self.s.theme, Theme::Light, "Light");
                ui.selectable_value(&mut self.s.theme, Theme::Dark, "Dark");
                let _ = (before, ctx);
            });
            self.hl_end(ui, h, &[SetTarget::Theme]);
            let h = hl_begin(ui);
            ui.horizontal(|ui| {
                ui.label("Order");
                let before = self.s.sort;
                ui.selectable_value(&mut self.s.sort, Sort::Family, "Font family (A–Z)");
                ui.selectable_value(&mut self.s.sort, Sort::Name, "Full name");
                ui.selectable_value(&mut self.s.sort, Sort::Index, "File");
                if before != self.s.sort {
                    self.dirty = true;
                }
            });
            self.hl_end(ui, h, &[SetTarget::Order]);
            let h = hl_begin(ui);
            ui.horizontal(|ui| {
                ui.label("Font-name contrast");
                ui.add(egui::Slider::new(&mut self.s.label_contrast, 0..=100).suffix("%"))
                    .on_hover_text("How strongly the small font names under each specimen stand out. 0% = invisible, 100% = full black (or white on dark cards). Default 10%.");
                if self.s.names_hidden {
                    ui.weak("(names are hidden by the eye button right now)");
                }
            });
            self.hl_end(ui, h, &[SetTarget::FontNames]);
            let h = hl_begin(ui);
            ui.horizontal(|ui| {
                ui.label("Family-name contrast");
                ui.add(egui::Slider::new(&mut self.s.family_contrast, 0..=100).suffix("%"))
                    .on_hover_text("How strongly the font-family name and count at the top of each card stand out. 0% = invisible, 100% = full black (or white on dark cards). Default 10%.");
            });
            self.hl_end(ui, h, &[SetTarget::FamilyNames]);
            let h = hl_begin(ui);
            ui.horizontal(|ui| {
                ui.label("Monitor halo fix");
                let before = self.s.edge_ring;
                ui.add(egui::Slider::new(&mut self.s.edge_ring, 0..=100).suffix("%"))
                    .on_hover_text("Many monitors sharpen the picture, which puts a light fringe around dark letters on coloured cards (or a dark fringe around light letters). This adds a faint ring that cancels it. Raise it until the fringe disappears on your screen. Default 0% (off).");
                if before != self.s.edge_ring {
                    if let Some(gv) = &mut self.glyph_view {
                        gv.tex.clear();
                    }
                }
            });
            self.hl_end(ui, h, &[SetTarget::EdgeRing]);
            ui.horizontal(|ui| {
                ui.label("Drawing");
                ui.selectable_value(&mut self.s.directx, false, "OpenGL");
                ui.selectable_value(&mut self.s.directx, true, "DirectX")
                    .on_hover_text("If letters show a glow or fringe that other programs don't have, try DirectX: some graphics drivers apply game effects (sharpening, FXAA, filters) to OpenGL programs. Takes effect after restarting TypoRust.");
                if self.s.directx != self.running_directx {
                    ui.weak("(restart TypoRust to switch)");
                }
            });
            ui.horizontal(|ui| {
                ui.label("View");
                for (id, name) in typorust::settings::VIEWS {
                    ui.selectable_value(&mut self.s.view, id.to_string(), name);
                }
            });
            ui.add_space(4.0);
            let h = hl_begin(ui);
            ui.label("Preview texts").on_hover_text("Right-click the preview box to switch between them. An empty preview box uses the default.");
            let def = self.s.default_preview;
            let builtin = typorust::settings::PREVIEW_TEXTS.len();
            let (mut set_def, mut remove, mut use_now) = (None, None, None);
            for (i, t) in self.s.preview_texts.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    if ui.radio(def == i, "").on_hover_text("Use as the default preview text").clicked() {
                        set_def = Some(i);
                    }
                    if i < builtin {
                        ui.label(t.replace('\n', " / "));
                    } else {
                        ui.add(egui::TextEdit::singleline(t).desired_width(420.0));
                    }
                    if ui.small_button("Use now").clicked() {
                        use_now = Some(t.clone());
                    }
                    if i >= builtin && ui.small_button("Remove").clicked() {
                        remove = Some(i);
                    }
                });
            }
            ui.horizontal(|ui| {
                let add = ui.add(egui::TextEdit::singleline(&mut self.new_preview).hint_text("Your own preview text").desired_width(420.0));
                let enter = add.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if (ui.button(" + ").on_hover_text("Add to the list").clicked() || enter) && !self.new_preview.trim().is_empty() {
                    let t = self.new_preview.trim().to_string();
                    if !self.s.preview_texts.contains(&t) {
                        self.s.preview_texts.push(t);
                    }
                    self.new_preview.clear();
                }
            });
            if let Some(i) = set_def {
                self.s.default_preview = i;
            }
            if let Some(i) = remove {
                self.s.preview_texts.remove(i);
                if self.s.default_preview == i {
                    self.s.default_preview = 0;
                } else if self.s.default_preview > i {
                    self.s.default_preview -= 1;
                }
            }
            if let Some(t) = use_now {
                self.s.preview_text = t;
            }
            let mut view_act = None;
            ui.horizontal(|ui| {
                if ui.button("Reset to default text").on_hover_text("Puts the default preview text (the selected one above) in the preview box").clicked() {
                    self.s.preview_text = self.s.default_preview_text();
                }
                if ui.add_enabled(!self.view_hist.is_empty(), egui::Button::new("Reset to last view")).on_hover_text("Back to the view before the last change").clicked() {
                    view_act = Some(ViewAct::Last);
                }
                if ui.button("Reset to default view").on_hover_text(DEFAULT_VIEW_HINT).clicked() {
                    view_act = Some(ViewAct::Default);
                }
            });
            if let Some(a) = view_act {
                self.view_action(a);
            }
            self.hl_end(ui, h, &[SetTarget::PreviewTexts]);
            ui.add_space(4.0);
            let h = hl_begin(ui);
            ui.horizontal(|ui| {
                ui.label("Categories view: typefaces per card");
                if ui.add(egui::DragValue::new(&mut self.s.category_card_count).range(1..=20)).on_hover_text("How many sample typefaces each category card shows (default 5). Saved automatically.").changed() {
                    self.dirty = true;
                }
            });
            self.hl_end(ui, h, &[SetTarget::PerCategoryCard]);
            let h = hl_begin(ui);
            ui.checkbox(&mut self.s.show_separators, "Subtle row separators (List view)");
            self.hl_end(ui, h, &[SetTarget::Separators]);
            if ui.checkbox(&mut self.s.system_in_views, "Show system fonts inside the category views too")
                .on_hover_text("Off: Windows system fonts only appear in \"All fonts\" and \"System Fonts\".")
                .changed()
            {
                self.dirty = true;
            }
        });
    }

    fn settings_colors(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let color_targets = [
            SetTarget::Color(ColorField::PageBg),
            SetTarget::Color(ColorField::CardBg),
            SetTarget::Color(ColorField::CardLine),
            SetTarget::Color(ColorField::ToolbarBg),
            SetTarget::CardLine,
        ];
        let force = self.force_open(&color_targets);
        egui::CollapsingHeader::new("Colors and cards").default_open(true).open(force).show(ui, |ui| {
            let dark = ctx.global_style().visuals.dark_mode;
            ui.weak(format!(
                "Editing the {} theme's colours (each theme keeps its own). Changes apply live and are saved automatically.",
                if dark { "dark" } else { "light" }
            ));
            let h = hl_begin(ui);
            ui.horizontal(|ui| {
                ui.label("Card line width");
                ui.add(egui::Slider::new(&mut self.s.card_line_width, 0.0..=6.0).step_by(0.5).fixed_decimals(1).suffix(" px"))
                    .on_hover_text("Outline around cards in the Cards and Categories views. 0 = no line.");
            });
            self.hl_end(ui, h, &[SetTarget::CardLine]);
            ui.horizontal(|ui| {
                if ui.button("Black page, white cards, no line").on_hover_text("Light theme: black background with white cards. Dark theme: the reverse (white background, black cards). Card line off.").clicked() {
                    self.s.colors_light.page_bg = Some([0, 0, 0]);
                    self.s.colors_light.card_bg = Some([255, 255, 255]);
                    self.s.colors_dark.page_bg = Some([255, 255, 255]);
                    self.s.colors_dark.card_bg = Some([0, 0, 0]);
                    self.s.card_line_width = 0.0;
                }
                if ui.button("Default colours").on_hover_text("Removes all custom colours (both themes) and turns the card line off: light gray page with white cards (light theme), dark gray page with black cards (dark theme).").clicked() {
                    self.s.colors_light = Default::default();
                    self.s.colors_dark = Default::default();
                    self.s.card_line_width = 0.0;
                    self.editing_color = None;
                }
            });
            let resolved = self.colors(ctx);
            let shown_of = |f: ColorField| match f {
                ColorField::PageBg => resolved.page,
                ColorField::CardBg => resolved.card,
                ColorField::CardLine => resolved.line,
                ColorField::ToolbarBg => resolved.toolbar,
            };
            let f = self.editing_color.unwrap_or(ColorField::PageBg);
            let h = hl_begin(ui);
            ui.horizontal_top(|ui| {
                // Left: which colour to edit.
                ui.vertical(|ui| {
                    ui.weak("Choose what to colour:");
                    egui::Grid::new("colors").num_columns(3).spacing([10.0, 6.0]).show(ui, |ui| {
                        for g in ColorField::ALL {
                            let sel = g == f;
                            let r = ui.add(egui::Button::new(g.label()).selected(sel).min_size(Vec2::new(170.0, 22.0)));
                            let (rect, sw) = ui.allocate_exact_size(Vec2::new(56.0, 20.0), Sense::click());
                            crate::colorpick::swatch(ui, rect, shown_of(g));
                            if r.clicked() || sw.clicked() {
                                self.editing_color = Some(g);
                                self.wheel_state = None;
                                self.eyedrop = None;
                            }
                            let custom = g.get(self.palette(dark)).is_some();
                            if custom {
                                if ui.small_button("Default").on_hover_text("Back to the default colour").clicked() {
                                    let pal = if dark { &mut self.s.colors_dark } else { &mut self.s.colors_light };
                                    *g.slot(pal) = None;
                                    self.wheel_state = None;
                                }
                            } else {
                                ui.weak("default");
                            }
                            ui.end_row();
                        }
                    });
                });
                ui.add_space(24.0);
                // Right: wheel for the selected colour, always visible.
                egui::Frame::group(ui.style()).show(ui, |ui| ui.vertical(|ui| {
                    ui.strong(format!("{} ({} theme)", f.label(), if dark { "dark" } else { "light" }));
                    let start = {
                        let c = shown_of(f);
                        [c.r(), c.g(), c.b()]
                    };
                    let pal = if dark { &mut self.s.colors_dark } else { &mut self.s.colors_light };
                    let mut c = f.get(pal).unwrap_or(start);
                    if crate::colorpick::wheel(ui, &mut c, &mut self.wheel_state) {
                        *f.slot(pal) = Some(c);
                    }
                    ui.horizontal(|ui| match self.eyedrop {
                        Some((t, _)) if t == f => {
                            let live = crate::colorpick::pixel_under_cursor().unwrap_or(c);
                            let (r, _) = ui.allocate_exact_size(Vec2::new(28.0, 20.0), Sense::hover());
                            crate::colorpick::swatch(ui, r, rgb(live));
                            ui.colored_label(ui.visuals().selection.stroke.color, "Click anywhere on the screen to pick that colour (Esc cancels)");
                        }
                        _ => {
                            if ui.button("Eyedropper").on_hover_text("Pick a colour from anywhere on your screen, including other windows").clicked() {
                                self.eyedrop = Some((f, false));
                            }
                        }
                    });
                }));
            });
            self.hl_end(ui, h, &color_targets);
        });
    }

    /// While the eyedropper is active: wait for the button release from the
    /// click that started it, then take the colour at the next press.
    fn poll_eyedropper(&mut self, ctx: &egui::Context) {
        let Some((f, armed)) = self.eyedrop else { return };
        ctx.request_repaint();
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            self.eyedrop = None;
            return;
        }
        let down = crate::colorpick::left_button_down() || (armed && ctx.input(|i| i.pointer.primary_pressed()));
        if !armed {
            if !down {
                self.eyedrop = Some((f, true));
            }
            return;
        }
        if down {
            if let Some(c) = crate::colorpick::pixel_under_cursor() {
                let dark = ctx.global_style().visuals.dark_mode;
                let pal = if dark { &mut self.s.colors_dark } else { &mut self.s.colors_light };
                *f.slot(pal) = Some(c);
                self.wheel_state = None;
            }
            self.eyedrop = None;
        }
    }

    fn settings_keys(&mut self, ui: &mut egui::Ui) {
        let force = self.force_open(&[SetTarget::Shortcuts]);
        egui::CollapsingHeader::new("Keyboard shortcuts").default_open(true).open(force).show(ui, |ui| {
            let h = hl_begin(ui);
            egui::Grid::new("keys").num_columns(2).spacing([24.0, 5.0]).show(ui, |ui| {
                let row = |ui: &mut egui::Ui, k: &str, v: &str| {
                    ui.strong(k);
                    ui.label(v);
                    ui.end_row();
                };
                row(ui, "-   /   =", "Smaller / larger font size (2 px per press)");
                row(ui, "Shift + -   /   Shift + =", "One column fewer / more (1–8; leaves Auto)");
                let defaults: Vec<String> = std::iter::once(typorust::settings::DEFAULT_HIDE_NAMES_SHORTCUT)
                    .chain(typorust::settings::DEFAULT_VIEW_SHORTCUTS)
                    .map(String::from)
                    .collect();
                for target in 0..4 {
                    let title = match target {
                        0 => "Hide / show font names".to_string(),
                        t => format!("{} view", typorust::settings::VIEWS[t - 1].1),
                    };
                    ui.strong(title);
                    ui.horizontal(|ui| {
                        let stored = if target == 0 { self.s.hide_names_shortcut.clone() } else { self.s.view_shortcuts[target - 1].clone() };
                        let cur = Shortcut::parse(&stored).map(|s| s.label()).unwrap_or_else(|| "(none)".into());
                        if self.capturing_shortcut == Some(target) {
                            ui.colored_label(ui.visuals().selection.stroke.color, "Press the new shortcut… (Esc cancels)");
                        } else {
                            ui.label(cur);
                            if ui.button("Change…").on_hover_text("Click, then press the key combination you want. Saved automatically.").clicked() {
                                self.capturing_shortcut = Some(target);
                            }
                            let def = &defaults[target];
                            let def_label = Shortcut::parse(def).map(|s| s.label()).unwrap_or_default();
                            if &stored != def && ui.button("Reset").on_hover_text(format!("Back to {def_label}")).clicked() {
                                if target == 0 {
                                    self.s.hide_names_shortcut = def.clone();
                                } else {
                                    self.s.view_shortcuts[target - 1] = def.clone();
                                }
                            }
                        }
                    });
                    ui.end_row();
                }
                row(ui, "Ctrl + F", "Search");
                row(ui, "Arrows, Page Up/Down, Home/End", "Move the selection (Cards: Up/Down within a family, Left/Right to the previous/next family)");
                row(ui, "Enter", "Details of the selected font");
                row(ui, "Ctrl+G  or  Alt+click", "Glyphs of the selected typeface");
                row(ui, "Right-click empty space", "Reset to last view / Reset to default view");
                row(ui, "Ctrl+Z", "Undo the last view change or Auto size (in a temporary view: undo marking)");
                row(ui, "Right-click the preview box", "Choose a preview text (an empty box uses the default)");
                row(ui, "Ctrl + C", "Copy the selected font's name");
                row(ui, "Space", "Mark / unmark for install (temporary view)");
                row(ui, "Esc", "Close details or Settings");
            });
            ui.weak("Keys without Ctrl or Alt (- = Shift+1 Space arrows …) work whenever you are not typing in a text box.");
            self.hl_end(ui, h, &[SetTarget::Shortcuts]);
        });
    }

    fn settings_folders(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.collapsing("Font sources", |ui| {
            ui.weak("Your library = installed fonts plus every folder listed here (searched recursively, read-only). To look at a folder or .zip without adding it, use \"...\" → Open … in temporary view.");
            ui.checkbox(&mut self.s.include_installed, "Include installed fonts (Windows and per-user)");
            let mut remove = None;
            for (i, f) in self.s.folders.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.small_button("Remove").on_hover_text("Stops indexing this folder after the next rescan. The folder itself is not touched.").clicked() {
                        remove = Some(i);
                    }
                    ui.label(f.display().to_string());
                });
            }
            if let Some(i) = remove {
                self.s.folders.remove(i);
            }
            ui.horizontal(|ui| {
                if ui.button("Add folder…").on_hover_text("Adds a folder to your library. Takes effect after Rescan.").clicked() {
                    if let Some(p) = rfd::FileDialog::new().pick_folder() {
                        if !self.s.folders.contains(&p) {
                            self.s.folders.push(p);
                        }
                    }
                }
                let scanning = self.scan_rx.is_some();
                if ui.add_enabled(!scanning, egui::Button::new("Rescan")).on_hover_text("Re-reads all sources. Unchanged files are skipped. Your categories and AI results are kept.").clicked() {
                    let _ = self.s.save();
                    self.start_scan(ctx);
                }
                if scanning {
                    ui.weak(&self.scan_msg);
                }
            });
            if !self.problems.is_empty() {
                ui.collapsing(format!("Files that could not be shown ({})", self.problems.len()), |ui| {
                    for (p, st, e) in &self.problems {
                        ui.label(format!("[{st}] {p} — {e}"));
                    }
                });
            }
        });
    }

    fn settings_categories(&mut self, ui: &mut egui::Ui) {
        ui.collapsing("Categories", |ui| {
            ui.weak("Categories are kept broad; finer details (slab, rounded, handwritten, condensed, …) are tags you can search for or pick at the bottom of the category menu.");
            ui.weak("Every change here is saved immediately.");
            let cats = self.cats.clone();
            let live: Vec<(String, String)> = cats.iter().filter(|c| c.merged_into.is_none()).map(|c| (c.id.clone(), c.name.clone())).collect();
            let mut changed = false;
            egui::Grid::new("cats").num_columns(4).spacing([14.0, 4.0]).show(ui, |ui| {
                ui.weak("In \"All design fonts\"");
                ui.weak("Name");
                ui.weak("Fonts");
                ui.weak("");
                ui.end_row();
                for c in cats.iter().filter(|c| c.merged_into.is_none()) {
                    let mut inc = c.include_in_all;
                    if ui.checkbox(&mut inc, "").on_hover_text("Show this category in \"All design fonts\". (\"All fonts\" always shows everything.)").changed() {
                        let _ = db::set_category_included(&self.conn, &c.id, inc);
                        changed = true;
                    }
                    let mut name = c.name.clone();
                    let r = ui.add_sized([340.0, 24.0], egui::TextEdit::singleline(&mut name)).on_hover_text("Rename (saved immediately).");
                    if r.changed() {
                        let _ = db::rename_category(&self.conn, &c.id, &name);
                        changed = true;
                    }
                    let count = self.library().iter().filter(|f| self.effective(f).0 == c.id).count();
                    ui.label(format!("{count}"));
                    egui::ComboBox::from_id_salt(format!("merge-{}", c.id))
                        .selected_text("Merge into…")
                        .width(200.0)
                        .show_ui(ui, |ui| {
                            for (id, n) in live.iter().filter(|(id, _)| id != &c.id) {
                                if ui.button(n).on_hover_text("Moves this category's fonts and your manual choices into that category and hides this one. Saved immediately; to undo, reassign fonts by hand.").clicked() {
                                    let _ = db::merge_category(&self.conn, &c.id, id);
                                    changed = true;
                                }
                            }
                        });
                    ui.end_row();
                }
            });
            ui.horizontal(|ui| {
                ui.add_sized([340.0, 24.0], egui::TextEdit::singleline(&mut self.new_cat_name).hint_text("New category name"));
                if ui.button("Create").on_hover_text("Adds an empty category. Assign fonts by right-clicking them → Assign category.").clicked() && !self.new_cat_name.trim().is_empty() {
                    let _ = db::create_category(&self.conn, self.new_cat_name.trim());
                    self.new_cat_name.clear();
                    changed = true;
                }
            });
            if changed {
                self.cats = db::categories(&self.conn).unwrap_or_default();
                self.dirty = true;
            }
        });
    }

    fn settings_vision(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.collapsing("Automatic sorting with a local AI model (optional)", |ui| {
            ui.label("Many fonts carry no style information, so they land in \"Unclassified\". A vision model on this PC can look at each font's letters and suggest a category plus descriptive tags.");
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.strong("How to use it");
                ui.label("1.  Choose a provider below and press Discover models. Pick a model (on the developer's PC, qwen3.5:27b sorted best).");
                ui.label("2.  Test with one font — sends a sample of Georgia (a known serif) and shows what the model answers. Nothing is saved.");
                ui.label(format!("3.  Try on {SAMPLE_BATCH} unclassified fonts — the list at the bottom then shows each font and where it would go."));
                ui.label("4.  If you like the results, Sort all unclassified fonts. It runs in the background (a few seconds per font); you can keep browsing, pause or cancel.");
                ui.label("5.  Review the list: Accept turns a suggestion into your own permanent choice, Reject discards it.");
                ui.weak("Categories stay broad (Serif, Sans Serif, Script & Handwritten, Display & Decorative, Monospace). Details become tags such as slab, rounded, geometric, condensed, high contrast — searchable, and listed at the bottom of the category menu.");
                ui.weak("Never changed by AI: your manual choices, symbol fonts, non-Latin fonts, monospace fonts (decided from font metadata), and the font files themselves.");
            });
            ui.add_space(4.0);
            if self.temp.is_some() {
                ui.colored_label(Color32::from_rgb(200, 120, 40), "Close the temporary view to sort your library.");
            }
            ui.horizontal(|ui| {
                ui.label("Provider");
                let v = &mut self.s.vision;
                ui.selectable_value(&mut v.provider, "none".into(), "Off").on_hover_text("No AI. Fonts are sorted only from their metadata.");
                ui.selectable_value(&mut v.provider, "ollama".into(), "Ollama");
                ui.selectable_value(&mut v.provider, "lmstudio".into(), "LM Studio");
                ui.selectable_value(&mut v.provider, "openai".into(), "Custom endpoint").on_hover_text("Any OpenAI-compatible server you enter. Font images are sent to it.");
            });
            let provider = self.s.vision.provider.clone();
            if provider != "none" {
                ui.horizontal(|ui| {
                    ui.label("Endpoint");
                    let v = &mut self.s.vision;
                    let url = match provider.as_str() {
                        "ollama" => &mut v.ollama_url,
                        "lmstudio" => &mut v.lmstudio_url,
                        _ => &mut v.openai_url,
                    };
                    ui.add(egui::TextEdit::singleline(url).desired_width(320.0));
                    if provider == "openai" {
                        ui.weak("explicitly configured; font images are sent here");
                    } else {
                        ui.weak("must be on this PC (localhost)");
                    }
                });
                ui.horizontal(|ui| {
                    if ui.add_enabled(self.vision.discover_rx.is_none(), egui::Button::new("Discover models"))
                        .on_hover_text("Asks the local server which installed models can read images. Read-only; nothing is downloaded or saved.")
                        .clicked()
                    {
                        let (tx, rx) = channel();
                        let v = self.s.vision.clone();
                        std::thread::spawn(move || {
                            let r = match v.provider.as_str() {
                                "ollama" => vision::discover_ollama(&v.ollama_url),
                                "lmstudio" => vision::discover_lmstudio(&v.lmstudio_url),
                                _ => Ok(Vec::new()),
                            };
                            let _ = tx.send(match r {
                                Ok(m) => {
                                    let n = m.len();
                                    (m, format!("{n} image-capable model(s) found on this PC"))
                                }
                                Err(e) => (Vec::new(), format!("Not reachable: {e}")),
                            });
                        });
                        self.vision.discover_rx = Some(rx);
                        self.vision.discover_msg = "Discovering…".into();
                    }
                    ui.weak(&self.vision.discover_msg);
                });
                ui.horizontal(|ui| {
                    ui.label("Model");
                    let sel = if self.s.vision.model.is_empty() { "(choose after Discover)".to_string() } else { self.s.vision.model.clone() };
                    egui::ComboBox::from_id_salt("model").selected_text(sel).width(360.0).show_ui(ui, |ui| {
                        for m in &self.vision.models {
                            ui.selectable_value(&mut self.s.vision.model, m.id.clone(), format!("{}  {}", m.id, m.detail));
                        }
                    });
                    if provider == "openai" {
                        ui.add(egui::TextEdit::singleline(&mut self.s.vision.model).hint_text("model id").desired_width(160.0));
                    }
                });
                ui.horizontal(|ui| {
                    if ui.add_enabled(self.vision.test_rx.is_none(), egui::Button::new("Test with one font"))
                        .on_hover_text("Sends one sample image (Georgia, a known serif) and shows the model's answer and what would happen with it. Nothing is saved.")
                        .clicked()
                    {
                        self.run_test();
                    }
                    ui.label(&self.vision.test_msg);
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut self.s.vision.auto_apply, "Apply AI results automatically when the model is at least")
                        .on_hover_text("On: answers at or above this confidence move the font into the suggested category and add its tags right away. Off: every answer is only a suggestion until you Accept it below.")
                        .changed()
                    {
                        self.dirty = true;
                    }
                    let mut pct = (self.s.vision.threshold * 100.0).round() as u32;
                    if ui.add_enabled(self.s.vision.auto_apply, egui::Slider::new(&mut pct, 50..=100).suffix("% sure"))
                        .on_hover_text("The model reports how sure it is. Below this value the answer is kept as a suggestion and the font stays where it was (usually Unclassified). Note: models tend to say 90–95% even when wrong, so review the list below.")
                        .changed()
                    {
                        self.s.vision.threshold = pct as f32 / 100.0;
                        self.dirty = true;
                    }
                });
                ui.separator();
                let running = self.vision.job_rx.is_some();
                let can = !running && self.temp.is_none();
                let unclassified: Vec<FaceKey> = self
                    .faces
                    .iter()
                    .filter(|f| Self::eligible(f) && self.effective(f).0 == classify::REVIEW && f.ai.as_ref().is_none_or(|a| a.status != "ok" && a.status != "rejected"))
                    .map(|f| f.key.clone())
                    .collect();
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(can && !unclassified.is_empty(), egui::Button::new(format!("Try on {SAMPLE_BATCH} unclassified fonts")))
                        .on_hover_text(format!("Sorts {SAMPLE_BATCH} fonts picked across your Unclassified list so you can see where they would go. Results are saved like any other run (Reject or Clear undoes them). Font files are never changed."))
                        .clicked()
                    {
                        let step = (unclassified.len() / SAMPLE_BATCH).max(1);
                        let keys = unclassified.iter().step_by(step).take(SAMPLE_BATCH).cloned().collect();
                        self.start_batch(ctx, keys, false);
                    }
                    if ui.add_enabled(can && !unclassified.is_empty(), egui::Button::new(format!("Sort all {} unclassified fonts", unclassified.len())))
                        .on_hover_text("Sends each Unclassified font to the model, one at a time, in the background. Results are saved in TypoRust's index (not in the fonts) and kept until you Reject them or Clear AI results. Fonts already done are skipped, so an interrupted run continues where it stopped.")
                        .clicked()
                    {
                        self.start_batch(ctx, unclassified.clone(), false);
                    }
                    if ui.add_enabled(can, egui::Button::new("Re-sort all fonts"))
                        .on_hover_text("Same as above for every font in your library except your manual choices and metadata-decided ones (symbols, non-Latin, monospace). Fonts already answered by this model are skipped.")
                        .clicked()
                    {
                        let keys = self.faces.iter().filter(|f| Self::eligible(f)).map(|f| f.key.clone()).collect();
                        self.start_batch(ctx, keys, false);
                    }
                    if ui.add_enabled(can, egui::Button::new("Retry failed"))
                        .on_hover_text("Asks the model again for fonts where it errored or gave an unusable answer.")
                        .clicked()
                    {
                        let keys = self.faces.iter().filter(|f| Self::eligible(f) && f.ai.as_ref().is_some_and(|a| a.status == "error" || a.status == "invalid")).map(|f| f.key.clone()).collect();
                        self.start_batch(ctx, keys, true);
                    }
                    if ui.add_enabled(can && self.selected.is_some(), egui::Button::new("Re-sort selected font"))
                        .on_hover_text("Asks the model again for the font selected in the grid, replacing its previous AI result.")
                        .clicked()
                    {
                        let k = self.selected.clone().unwrap();
                        self.start_batch(ctx, vec![k], true);
                    }
                    if let Some(c) = self.vision.ctrl.clone() {
                        let paused = c.paused.load(Ordering::Relaxed);
                        if ui.button(if paused { "Resume" } else { "Pause" }).on_hover_text("Pauses after the current font. Nothing is lost.").clicked() {
                            c.paused.store(!paused, Ordering::Relaxed);
                        }
                        if ui.button("Cancel").on_hover_text("Stops after the current font. Results so far are kept; starting again continues with the rest.").clicked() {
                            c.cancel.store(true, Ordering::Relaxed);
                        }
                    }
                    if ui.add_enabled(!running, egui::Button::new("Clear AI results…"))
                        .on_hover_text("Deletes every AI answer (asks first). Fonts go back to metadata-based categories. Your manual choices are kept.")
                        .clicked()
                    {
                        self.vision.confirm_clear = true;
                    }
                });
                if self.vision.confirm_clear {
                    ui.horizontal(|ui| {
                        ui.colored_label(Color32::from_rgb(200, 90, 60), "Delete all AI answers? This cannot be undone (you can run the model again).");
                        if ui.button("Delete").clicked() {
                            let _ = db::clear_ai(&self.conn);
                            self.vision.confirm_clear = false;
                            self.reload();
                        }
                        if ui.button("Keep").clicked() {
                            self.vision.confirm_clear = false;
                        }
                    });
                }
                if !self.vision.progress.is_empty() {
                    ui.label(&self.vision.progress);
                }
            }
            self.results_list(ui, ctx);
        });
    }

    /// Where fonts went: specimen, suggested category, tags, status, actions.
    fn results_list(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if self.temp.is_some() {
            return;
        }
        let since = self.vision.batch_started;
        let filter = self.vision.results_filter;
        let rows_init: Vec<usize> = (0..self.faces.len())
            .filter(|&i| {
                let f = &self.faces[i];
                let Some(ai) = &f.ai else { return false };
                match filter {
                    ResultsFilter::LastBatch => since > 0 && ai.created >= since,
                    ResultsFilter::Suggestions => ai.status == "ok" && f.manual.is_none() && !self.ai_applied(f) && !classify::is_deterministic(&f.rule_cat),
                    ResultsFilter::All => true,
                }
            })
            .collect();
        let mut rows = rows_init;
        rows.sort_by_key(|&i| std::cmp::Reverse(self.faces[i].ai.as_ref().map(|a| a.created).unwrap_or(0)));
        ui.separator();
        ui.horizontal(|ui| {
            ui.strong(format!("AI results ({})", rows.len()));
            if since > 0 {
                ui.selectable_value(&mut self.vision.results_filter, ResultsFilter::LastBatch, "Last run");
            }
            ui.selectable_value(&mut self.vision.results_filter, ResultsFilter::Suggestions, "Suggestions waiting for you");
            ui.selectable_value(&mut self.vision.results_filter, ResultsFilter::All, "All");
        });
        if rows.is_empty() {
            ui.weak("No AI results yet.");
            return;
        }
        let ppp = ctx.pixels_per_point();
        let ink = ui.visuals().strong_text_color();
        let frame_start = std::time::Instant::now();
        let mut accept: Option<(FaceKey, String)> = None;
        let mut reject: Option<FaceKey> = None;
        let mut undo: Option<FaceKey> = None;
        let mut pending = false;
        egui::ScrollArea::vertical().id_salt("results").max_height(460.0).show(ui, |ui| {
            egui::Grid::new("results-grid").num_columns(6).spacing([14.0, 6.0]).striped(true).show(ui, |ui| {
                ui.weak("Sample");
                ui.weak("Font");
                ui.weak("Goes to");
                ui.weak("Tags");
                ui.weak("Status");
                ui.weak("");
                ui.end_row();
                for &i in rows.iter().take(300) {
                    let f = &self.faces[i];
                    let ai = f.ai.as_ref().unwrap();
                    let may = frame_start.elapsed().as_secs_f32() * 1000.0 < RENDER_BUDGET_MS;
                    match specimen(&mut self.store, &mut self.renderer, &mut self.tex, self.frame_no, ctx, f, THUMB_TEXT, (22.0 * ppp).round(), (220.0 * ppp) as usize, may, (ui.visuals().panel_fill, ink), self.s.edge_ring) {
                        Some(sp) => {
                            ui.add(egui::Image::new((sp.id, Vec2::new(sp.size[0] as f32 / ppp, sp.size[1] as f32 / ppp))).tint(ink));
                        }
                        None => {
                            pending = true;
                            ui.add_space(220.0);
                        }
                    }
                    ui.label(f.meta.display_name());
                    let goes = if ai.status == "ok" || ai.status == "rejected" {
                        format!("{} · {:.0}% sure", self.cat_name(&ai.category), ai.confidence * 100.0)
                    } else {
                        "—".into()
                    };
                    ui.label(goes).on_hover_text(if ai.reason.is_empty() { "No description from the model.".to_string() } else { format!("What the model saw: {}", ai.reason) });
                    ui.label(if ai.tags.is_empty() { "—".into() } else { ai.tags.join(", ") });
                    ui.label(self.ai_status_text(f));
                    ui.horizontal(|ui| {
                        if ai.status == "ok" && f.manual.is_none() {
                            if ui.small_button("Accept").on_hover_text("Makes this category your own manual choice for the font (permanent, survives rescans and future AI runs). Its tags are kept.").clicked() {
                                accept = Some((f.key.clone(), ai.category.clone()));
                            }
                            if ui.small_button("Reject").on_hover_text("Discards this answer: the font stays where metadata put it and the model will not be asked again for it unless you Re-sort it.").clicked() {
                                reject = Some(f.key.clone());
                            }
                        } else if f.manual.is_some() {
                            if ui.small_button("Undo my choice").on_hover_text("Removes your manual category for this font.").clicked() {
                                undo = Some(f.key.clone());
                            }
                        }
                    });
                    ui.end_row();
                }
            });
        });
        if pending {
            ctx.request_repaint();
        }
        if let Some((k, c)) = accept {
            self.set_manual(&k, Some(&c));
        }
        if let Some(k) = reject {
            let _ = db::reject_ai(&self.conn, &k);
            self.reload();
        }
        if let Some(k) = undo {
            self.set_manual(&k, None);
        }
    }

    fn run_test(&mut self) {
        let provider = match vision::make_provider(&self.s.vision) {
            Ok(p) => p,
            Err(e) => {
                self.vision.test_msg = e;
                return;
            }
        };
        let lib = self.library();
        let face = lib
            .iter()
            .find(|f| f.meta.family == "Georgia" && f.meta.weight == 400 && !f.meta.italic)
            .or_else(|| lib.iter().find(|f| f.meta.latin_coverage >= 0.99))
            .cloned();
        let Some(face) = face else {
            self.vision.test_msg = "No Latin font indexed to test with.".into();
            return;
        };
        let names: HashMap<String, String> = self.cats.iter().map(|c| (c.id.clone(), c.name.clone())).collect();
        let auto = self.s.vision.auto_apply;
        let thr = self.s.vision.threshold;
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let png = std::fs::read(face.path()).ok().and_then(|d| typorust::render::specimen_png(&d, face.key.face_index, &face.meta.coords, "", true));
            let msg = match png {
                None => "Could not render the test image.".into(),
                Some(png) => match vision::test_provider(provider.as_ref(), &png) {
                    Ok((v, t)) => {
                        let cat = names.get(&v.primary_category).cloned().unwrap_or(v.primary_category.clone());
                        let tags = if v.style_tags.is_empty() { "none".into() } else { v.style_tags.join(", ") };
                        let what = if auto && v.confidence >= thr {
                            format!("would be applied automatically (≥ {:.0}%)", thr * 100.0)
                        } else {
                            "would be kept as a suggestion for you to review".into()
                        };
                        format!(
                            "{} → {cat} · tags: {tags} · {:.0}% sure → {what}. Took {:.1} s. Nothing was saved.",
                            face.meta.display_name(),
                            v.confidence * 100.0,
                            t.as_secs_f32()
                        )
                    }
                    Err(e) => format!("Failed: {e}"),
                },
            };
            let _ = tx.send(msg);
        });
        self.vision.test_rx = Some(rx);
        self.vision.test_msg = "Testing (the first call may take a while to load the model)…".into();
    }
}

fn installed_hashes(library: &[Face]) -> HashSet<String> {
    library
        .iter()
        .filter(|f| matches!(f.origin, Origin::System | Origin::Installed))
        .map(|f| f.key.hash.clone())
        .collect()
}

#[derive(Clone)]
enum MenuAction {
    Details,
    Reveal,
    CopyName,
    CopyFamily,
    Assign(String),
    ClearManual,
    Reclassify,
    ToggleMark,
    Glyphs,
    View(ViewAct),
    Setting(SetTarget),
}

#[derive(Clone, Copy)]
enum ViewAct {
    Last,
    Default,
}

const DEFAULT_VIEW_HINT: &str = "Everything back to the defaults: system theme, gray page with white cards (default colours), no card line, Cards, All fonts, 3 columns, 28 px, A–Z, font names hidden, name contrasts 10%, 5 typefaces per category card, default preview text. Reset to last view undoes it.";

/// "Reset to last view" / "Reset to default view" menu entries.
fn view_menu_items(ui: &mut egui::Ui, has_last: bool) -> Option<ViewAct> {
    let mut a = None;
    if ui
        .add_enabled(has_last, egui::Button::new("Reset to last view"))
        .on_hover_text("Back to the view before the last change (view, category, columns, size, order, names)")
        .on_disabled_hover_text("No earlier view yet")
        .clicked()
    {
        a = Some(ViewAct::Last);
    }
    if ui.button("Reset to default view").on_hover_text(DEFAULT_VIEW_HINT).clicked() {
        a = Some(ViewAct::Default);
    }
    if a.is_some() {
        ui.close();
    }
    a
}

fn face_menu(ui: &mut egui::Ui, cats: &[(String, String)], has_manual: bool, in_temp: bool, marked: bool, has_last: bool, settings: &[(SetTarget, &'static str)]) -> Option<MenuAction> {
    let mut a = None;
    if in_temp && ui.button(egui::RichText::new(if marked { "Unmark for install" } else { "Mark for install" }).strong()).clicked() {
        a = Some(MenuAction::ToggleMark);
    }
    if ui.button("Details…").clicked() {
        a = Some(MenuAction::Details);
    }
    if ui.button("Glyphs…").on_hover_text("All glyphs in this typeface (Alt+click a specimen, or Ctrl+G)").clicked() {
        a = Some(MenuAction::Glyphs);
    }
    if ui.button("Reveal file").clicked() {
        a = Some(MenuAction::Reveal);
    }
    if ui.button("Copy name").clicked() {
        a = Some(MenuAction::CopyName);
    }
    if ui.button("Copy font family name").clicked() {
        a = Some(MenuAction::CopyFamily);
    }
    if !in_temp {
        ui.menu_button("Assign category", |ui| {
            ui.weak("Your choice is permanent: it survives rescans and AI runs.");
            for (id, name) in cats {
                if ui.button(name).clicked() {
                    a = Some(MenuAction::Assign(id.clone()));
                }
            }
            if has_manual {
                ui.separator();
                if ui.button("Clear my category choice").clicked() {
                    a = Some(MenuAction::ClearManual);
                }
            }
        });
        if ui.button("Re-sort with local AI model").on_hover_text("Asks the configured model again for this font; its answer replaces the previous AI result.").clicked() {
            a = Some(MenuAction::Reclassify);
        }
    }
    ui.separator();
    for (t, label) in settings {
        if ui.button(*label).on_hover_text("Opens Settings at this option").clicked() {
            a = Some(MenuAction::Setting(*t));
        }
    }
    if !settings.is_empty() {
        ui.separator();
    }
    if let Some(v) = view_menu_items(ui, has_last) {
        a = Some(MenuAction::View(v));
    }
    if a.is_some() {
        ui.close();
    }
    a
}

/// Open Explorer with the file selected (read-only). For zip members, the zip.
fn reveal(p: &Path) {
    let s = p.display().to_string();
    let real = s.split(tempview::ZIP_SEP).next().unwrap_or(&s).to_string();
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer.exe").arg(format!("/select,{real}")).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = real;
    }
}

/// UI text uses the native Windows UI fonts, read in place from the system
/// font folder. No fonts are bundled in the executable.
fn install_ui_font(ctx: &egui::Context) {
    let dir = scan::system_font_dir();
    let mut fonts = egui::FontDefinitions::empty();
    let mut load = |key: &str, files: &[&str]| -> bool {
        for f in files {
            if let Ok(bytes) = std::fs::read(dir.join(f)) {
                fonts.font_data.insert(key.into(), Arc::new(egui::FontData::from_owned(bytes)));
                return true;
            }
        }
        false
    };
    let ui = load("ui", &["segoeui.ttf", "arial.ttf", "tahoma.ttf"]);
    let sym = load("sym", &["seguisym.ttf"]);
    let mono = load("mono", &["consola.ttf", "cour.ttf"]);
    let mut prop = Vec::new();
    if ui {
        prop.push("ui".to_string());
    }
    if sym {
        prop.push("sym".to_string());
    }
    let mut monos = Vec::new();
    if mono {
        monos.push("mono".to_string());
    }
    monos.extend(prop.clone());
    if prop.is_empty() {
        eprintln!("[TypoRust] no system UI font found; labels may not render");
        return;
    }
    fonts.families.insert(egui::FontFamily::Proportional, prop);
    fonts.families.insert(egui::FontFamily::Monospace, monos);
    ctx.set_fonts(fonts);
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.frame_no += 1;
        self.poll(&ctx);
        self.poll_eyedropper(&ctx);
        self.handle_keys(&ctx);
        if self.applied_theme != Some(self.s.theme) {
            self.apply_theme(&ctx);
            self.applied_theme = Some(self.s.theme);
        }
        let colors = self.colors(&ctx);
        egui::Panel::top("toolbar")
            .frame(egui::Frame::side_top_panel(ui.style()).fill(colors.toolbar).inner_margin(egui::Margin::symmetric(6, 4)))
            .show(ui, |ui| {
                let bg = ui.interact(ui.max_rect(), egui::Id::unique("toolbar_bg"), Sense::click());
                self.toolbar(ui);
                self.bg_menu(&bg, &[(SetTarget::Color(ColorField::ToolbarBg), "Toolbar colour…"), (SetTarget::Theme, "Theme (light / dark)…"), (SetTarget::Shortcuts, "Keyboard shortcuts…")]);
            });
        if self.temp.is_some() {
            egui::Panel::top("tempbar")
                .frame(egui::Frame::side_top_panel(ui.style()).fill(colors.toolbar).inner_margin(egui::Margin::symmetric(6, 3)))
                .show(ui, |ui| {
                    let bg = ui.interact(ui.max_rect(), egui::Id::unique("tempbar_bg"), Sense::click());
                    self.temp_bar(ui);
                    self.bg_menu(&bg, &[(SetTarget::Color(ColorField::ToolbarBg), "Bar colour…")]);
                });
        }
        if self.dirty {
            self.refilter();
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::central_panel(ui.style()).fill(colors.page).inner_margin(egui::Margin::same(0)))
            .show(ui, |ui| {
                let bg = ui.interact(ui.max_rect(), egui::Id::unique("page_bg"), Sense::click());
                self.main_view(ui);
                let items = self.page_items();
                self.bg_menu(&bg, &items);
            });
        self.track_view(&ctx);
        self.details_window(&ctx);
        self.glyph_window(&ctx);
        self.settings_window(&ctx);
        self.temp_dialogs(&ctx);
        if let Some(e) = self.open_error.clone() {
            let mut ok = false;
            egui::Window::new("Cannot open").collapsible(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(&ctx, |ui| {
                ui.label(e);
                ok = ui.button("OK").clicked();
            });
            if ok {
                self.open_error = None;
            }
        }
        if !self.first_paint_logged && !self.visible.is_empty() {
            self.first_paint_logged = true;
            let msg = format!("first screen with {} specimens after {} ms", self.visible.len(), self.startup.elapsed().as_millis());
            eprintln!("[TypoRust] {msg}");
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(typorust::settings::data_dir().join("perf.log")) {
                let _ = writeln!(f, "{} {msg}; {}", db::now(), self.perf);
            }
            self.status = msg;
        }
        if self.frame_no % 30 == 0 {
            let now = serde_json::to_string(&self.s).unwrap_or_default();
            if now != self.saved {
                let _ = self.s.save();
                self.saved = now;
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let _ = self.s.save();
    }
}
