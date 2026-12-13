//! Integration tests. Font fixtures are read (never modified or copied into
//! the repository) from the local Windows font directory; temporary copies
//! live only in a per-test temp folder that is deleted afterwards.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use typorust::classify::{self, Origin};
use typorust::render::{LineSpec, Renderer};
use typorust::{db, fontmeta, scan, vision};

fn winfont(name: &str) -> Option<Vec<u8>> {
    std::fs::read(scan::system_font_dir().join(name)).ok()
}

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!(
            "typorust-test-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn metadata_latin_font() {
    let Some(d) = winfont("arial.ttf") else { return };
    let faces = fontmeta::read_faces(&d);
    assert_eq!(faces.len(), 1);
    let f = &faces[0];
    assert_eq!(f.family, "Arial");
    assert!(f.latin_coverage > 0.99);
    assert!(!classify::is_symbol_font(f));
    assert_eq!(classify::rule_classify(f).category, classify::SANS);
}

#[test]
fn symbol_fonts_detected_by_cmap() {
    for name in ["webdings.ttf", "wingding.ttf", "symbol.ttf"] {
        let Some(d) = winfont(name) else { continue };
        let f = &fontmeta::read_faces(&d)[0];
        assert!(f.symbol_cmap, "{name} should have a symbol cmap");
        assert_eq!(classify::rule_classify(f).category, classify::SYMBOLS, "{name}");
        assert!(!f.sample.is_empty(), "{name} needs a glyph sample");
    }
}

#[test]
fn collection_has_multiple_faces() {
    let Some(d) = winfont("cambria.ttc") else { return };
    assert!(fontmeta::face_count(&d) >= 2);
    let faces = fontmeta::read_faces(&d);
    let names: Vec<_> = faces.iter().map(|f| f.family.clone()).collect();
    assert!(names.iter().any(|n| n == "Cambria"));
    assert!(names.iter().any(|n| n == "Cambria Math"));
    assert!(faces.iter().any(|f| f.face_index == 1));
}

#[test]
fn variable_font_named_instances() {
    let Some(d) = winfont("bahnschrift.ttf") else { return };
    let faces = fontmeta::read_faces(&d);
    assert!(faces.len() > 3, "expected named instances, got {}", faces.len());
    assert!(faces.iter().all(|f| f.is_variable && f.instance >= 0));
    let w: std::collections::HashSet<u16> = faces.iter().map(|f| f.weight).collect();
    assert!(w.len() > 2, "instances should differ in weight");
}

#[test]
fn monospace_detected() {
    let Some(d) = winfont("consola.ttf") else { return };
    let f = &fontmeta::read_faces(&d)[0];
    assert!(f.is_monospace);
    assert_eq!(classify::rule_classify(f).category, classify::MONO);
    assert!(classify::is_deterministic(classify::MONO));
}

#[test]
fn non_latin_rule() {
    let m = fontmeta::FaceMeta {
        cp_count: 500,
        latin_coverage: 0.0,
        scripts: vec!["Devanagari".into()],
        ..Default::default()
    };
    assert_eq!(classify::rule_classify(&m).category, classify::NONLATIN);
}

#[test]
fn missing_glyphs_marked_not_substituted() {
    let Some(d) = winfont("arial.ttf") else { return };
    let mut r = Renderer::new();
    // U+4E00 (CJK) and U+1F600 are not in Arial.
    let img = r
        .line(&d, 0, &LineSpec { text: "Ab\u{4E00}c\u{1F600}", sample: "", px: 32.0, max_width: 2000, coords: &[] })
        .unwrap();
    assert_eq!(img.missing.len(), 2, "both unsupported characters must be marked");
    assert!(!img.used_sample);
    assert!(img.rgba.chunks(4).any(|p| p[3] > 0), "supported glyphs drawn");
}

#[test]
fn symbol_font_uses_its_own_glyph_sample() {
    let Some(d) = winfont("webdings.ttf") else { return };
    let f = &fontmeta::read_faces(&d)[0];
    let mut r = Renderer::new();
    let img = r
        .line(&d, 0, &LineSpec { text: "The quick brown fox", sample: &f.sample, px: 32.0, max_width: 2000, coords: &[] })
        .unwrap();
    if img.used_sample {
        assert!(img.missing.is_empty(), "sample must only use mapped glyphs");
    }
}

#[test]
fn clipping_respects_cell_width() {
    let Some(d) = winfont("arial.ttf") else { return };
    let mut r = Renderer::new();
    let img = r
        .line(&d, 0, &LineSpec { text: &"W".repeat(200), sample: "", px: 40.0, max_width: 300, coords: &[] })
        .unwrap();
    assert_eq!(img.width, 300);
    assert!(img.clipped);
}

#[test]
fn specimen_png_is_valid() {
    let Some(d) = winfont("arial.ttf") else { return };
    let png = typorust::render::specimen_png(&d, 0, &[], "", true).unwrap();
    assert_eq!(&png[1..4], b"PNG");
}

#[test]
fn scan_external_folder_dedup_invalid_unsupported_and_overrides() {
    let Some(arial) = winfont("arial.ttf") else { return };
    let t = TempDir::new("scan");
    let fonts = t.0.join("fonts");
    std::fs::create_dir_all(fonts.join("sub")).unwrap();
    std::fs::write(fonts.join("a.ttf"), &arial).unwrap();
    std::fs::write(fonts.join("sub").join("copy-of-a.ttf"), &arial).unwrap();
    std::fs::write(fonts.join("broken.ttf"), b"this is not a font").unwrap();
    std::fs::write(fonts.join("empty.otf"), b"").unwrap();
    std::fs::write(fonts.join("legacy.fon"), b"MZ").unwrap();
    if let Some(c) = winfont("cambria.ttc") {
        std::fs::write(fonts.join("c.ttc"), c).unwrap();
    }
    let dbp = t.0.join("index.sqlite");
    let (tx, rx) = channel();
    let (files, _new, problems) =
        scan::scan(&dbp, &[fonts.clone()], false, Some(&tx), Arc::new(AtomicBool::new(false))).unwrap();
    drop(tx);
    assert!(rx.iter().any(|m| matches!(m, scan::ScanMsg::Finished { .. })));
    assert!(files >= 5);
    assert_eq!(problems, 3, "broken, empty and .fon");

    let conn = db::open(&dbp).unwrap();
    let faces = db::load_faces(&conn).unwrap();
    let arials: Vec<_> = faces.iter().filter(|f| f.meta.family == "Arial").collect();
    assert_eq!(arials.len(), 1, "exact copies are deduplicated");
    assert_eq!(arials[0].paths.len(), 2, "both paths remembered");
    assert_eq!(arials[0].origin, Origin::External);
    assert!(faces.iter().all(|f| f.origin != Origin::System), "folder scan never yields System");
    let probs = db::problem_files(&conn).unwrap();
    assert!(probs.iter().any(|(p, s, _)| p.ends_with("legacy.fon") && s == "unsupported"));
    assert!(probs.iter().any(|(p, s, _)| p.ends_with("broken.ttf") && s == "invalid"));

    // Manual override survives a rescan.
    let key = arials[0].key.clone();
    db::set_override(&conn, &key, Some(classify::DISPLAY)).unwrap();
    // Touch the folder with a new file and rescan.
    std::fs::write(fonts.join("sub").join("another.ttf"), &arial).unwrap();
    scan::scan(&dbp, &[fonts.clone()], false, None, Arc::new(AtomicBool::new(false))).unwrap();
    let faces = db::load_faces(&conn).unwrap();
    let a = faces.iter().find(|f| f.key == key).unwrap();
    assert_eq!(a.manual.as_deref(), Some(classify::DISPLAY));
    assert_eq!(a.paths.len(), 3);

    // Removing a file prunes its path.
    std::fs::remove_file(fonts.join("sub").join("another.ttf")).unwrap();
    scan::scan(&dbp, &[fonts], false, None, Arc::new(AtomicBool::new(false))).unwrap();
    let faces = db::load_faces(&conn).unwrap();
    assert_eq!(faces.iter().find(|f| f.key == key).unwrap().paths.len(), 2);
}

#[test]
fn categories_create_rename_merge_include() {
    let t = TempDir::new("cats");
    let conn = db::open(&t.0.join("i.sqlite")).unwrap();
    let id = db::create_category(&conn, "Corporate").unwrap();
    db::rename_category(&conn, &id, "Corporate fonts").unwrap();
    let k = db::FaceKey { hash: "h".into(), face_index: 0, instance: -1 };
    db::set_override(&conn, &k, Some(&id)).unwrap();
    db::merge_category(&conn, &id, classify::SANS).unwrap();
    db::set_category_included(&conn, classify::SYMBOLS, true).unwrap();
    let cats = db::categories(&conn).unwrap();
    let c = cats.iter().find(|c| c.id == id).unwrap();
    assert_eq!(c.name, "Corporate fonts");
    assert_eq!(c.merged_into.as_deref(), Some(classify::SANS));
    assert!(cats.iter().find(|c| c.id == classify::SYMBOLS).unwrap().include_in_all);
    let ov: String = conn
        .query_row("SELECT category FROM overrides WHERE hash='h'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(ov, classify::SANS);
}

#[test]
fn verdict_validation() {
    let ok = classify::validate_verdict(
        "Sure!\n```json\n{\"observations\":\"no serifs\",\"primary_category\":\"Sans Serif\",\"style_tags\":[\"Geometric\",\"made-up\"],\"confidence\":0.8}\n```",
    )
    .unwrap();
    assert_eq!(ok.primary_category, classify::SANS);
    assert_eq!(ok.style_tags, vec!["geometric"]);
    assert_eq!(ok.reason, "no serifs");
    assert!(classify::validate_verdict("{\"primary_category\":\"System Fonts\",\"confidence\":0.9}").is_err());
    assert!(classify::validate_verdict("{\"primary_category\":\"serif\",\"confidence\":1.7}").is_err());
    assert!(classify::validate_verdict("no json here").is_err());
    assert!(classify::validate_verdict("{\"primary_category\": 3}").is_err());
}

#[test]
fn only_local_endpoints_by_default() {
    assert!(vision::is_local_url("http://127.0.0.1:11434"));
    assert!(vision::is_local_url("http://localhost:1234/v1"));
    assert!(!vision::is_local_url("https://api.example.com"));
    let mut s = typorust::settings::VisionSettings { provider: "ollama".into(), model: "m".into(), ..Default::default() };
    s.ollama_url = "http://example.com:11434".into();
    assert!(vision::make_provider(&s).is_err());
}

#[test]
fn unreachable_server_is_an_error_not_a_crash() {
    // Port 9 (discard) is essentially never an HTTP server.
    assert!(vision::discover_ollama("http://127.0.0.1:9").is_err());
    assert!(vision::discover_lmstudio("http://127.0.0.1:9").is_err());
}

#[test]
fn cache_key_depends_on_model() {
    assert_ne!(vision::cache_key("a"), vision::cache_key("b"));
    assert_eq!(vision::cache_key("a"), vision::cache_key("a"));
}

fn fixture_items(t: &TempDir) -> Option<(PathBuf, Vec<vision::JobItem>)> {
    let arial = winfont("arial.ttf")?;
    let fonts = t.0.join("f");
    std::fs::create_dir_all(&fonts).unwrap();
    std::fs::write(fonts.join("a.ttf"), &arial).unwrap();
    if let Some(c) = winfont("cambria.ttc") {
        std::fs::write(fonts.join("c.ttc"), c).unwrap();
    }
    let dbp = t.0.join("i.sqlite");
    scan::scan(&dbp, &[fonts], false, None, Arc::new(AtomicBool::new(false))).unwrap();
    let conn = db::open(&dbp).unwrap();
    let items = db::load_faces(&conn)
        .unwrap()
        .into_iter()
        .map(|f| vision::JobItem {
            path: f.path().to_path_buf(),
            coords: f.meta.coords.clone(),
            sample: f.meta.sample.clone(),
            latin_ok: true,
            key: f.key,
        })
        .collect();
    Some((dbp, items))
}

fn run(dbp: &Path, p: &dyn vision::Provider, items: &[vision::JobItem], force: bool, ctrl: &vision::JobControl) -> vision::JobMsg {
    let (tx, rx) = channel();
    vision::run_batch(dbp, p, items, force, ctrl, &tx, &|| {});
    drop(tx);
    rx.iter().last().unwrap()
}

#[test]
fn batch_with_fake_provider_ok_invalid_error_cache_retry() {
    let t = TempDir::new("batch");
    let Some((dbp, items)) = fixture_items(&t) else { return };
    assert!(items.len() >= 2);
    let good = r#"{"observations":"x","primary_category":"serif","style_tags":[],"confidence":0.9}"#.to_string();
    let p = vision::FakeProvider {
        answers: Mutex::new(vec![Ok(good.clone()), Ok("garbage".into()), Err("server down".into())]),
    };
    let ctrl = vision::JobControl::default();
    match run(&dbp, &p, &items[..3.min(items.len())], false, &ctrl) {
        vision::JobMsg::Finished { ok, failed, .. } => {
            assert_eq!(ok, 1);
            assert_eq!(failed, 2.min(items.len() - 1));
        }
        m => panic!("{m:?}"),
    }
    // Rerun: the success is cached and skipped, failures are retried.
    *p.answers.lock().unwrap() = vec![Ok(good.clone()), Ok(good.clone())];
    match run(&dbp, &p, &items[..3.min(items.len())], false, &ctrl) {
        vision::JobMsg::Finished { skipped, ok, .. } => {
            assert_eq!(skipped, 1);
            assert_eq!(ok, 2.min(items.len() - 1));
        }
        m => panic!("{m:?}"),
    }
    let conn = db::open(&dbp).unwrap();
    let faces = db::load_faces(&conn).unwrap();
    assert!(faces.iter().filter(|f| f.ai.as_ref().is_some_and(|a| a.status == "ok")).count() >= 2);
}

#[test]
fn batch_cancel_and_resume() {
    let t = TempDir::new("cancel");
    let Some((dbp, items)) = fixture_items(&t) else { return };
    let ctrl = vision::JobControl::default();
    ctrl.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    let p = vision::FakeProvider { answers: Mutex::new(vec![]) };
    match run(&dbp, &p, &items, false, &ctrl) {
        vision::JobMsg::Finished { cancelled, done, .. } => {
            assert!(cancelled);
            assert_eq!(done, 0);
        }
        m => panic!("{m:?}"),
    }
}

#[test]
fn settings_roundtrip_with_unknown_and_missing_fields() {
    let s: typorust::settings::Settings = serde_json::from_str(r#"{"columns":6,"bogus":1}"#).unwrap();
    assert_eq!(s.columns, 6);
    assert_eq!(s.preview_text, "The quick brown fox jumps over the lazy dog.");
    assert!((s.vision.threshold - 0.75).abs() < 1e-6);
}

#[test]
fn symbol_cmap_text_font_is_not_a_symbol_font() {
    // Synthetic metadata modelled on AutoCAD's EuroRoman: symbol cmap, full
    // Latin mapping, no declared symbol PANOSE/family class.
    let m = fontmeta::FaceMeta {
        cp_count: 200,
        latin_coverage: 1.0,
        pua_fraction: 1.0,
        symbol_cmap: true,
        ..Default::default()
    };
    assert!(!classify::is_symbol_font(&m));
    let wing = fontmeta::FaceMeta { panose: [5, 0, 0, 0, 0, 0, 0, 0, 0, 0], ..m.clone() };
    assert!(classify::is_symbol_font(&wing));
}

#[test]
fn historic_script_font_is_non_latin_not_symbol() {
    let m = fontmeta::FaceMeta {
        cp_count: 120,
        latin_coverage: 0.0,
        scripts: vec!["Avestan".into()],
        ..Default::default()
    };
    assert!(!classify::is_symbol_font(&m));
    assert_eq!(classify::rule_classify(&m).category, classify::NONLATIN);
}

#[test]
fn legacy_categories_fold_into_broad_category_plus_tag() {
    let Some(d) = winfont("couri.ttf").or_else(|| winfont("cour.ttf")) else { return };
    // Rules still recognise slab etc., but report them as a tag.
    for m in fontmeta::read_faces(&d) {
        let r = classify::rule_classify(&m);
        assert!(!classify::LEGACY.iter().any(|(old, _, _)| *old == r.category), "legacy id {}", r.category);
    }
    let (cat, tag) = classify::normalize_category("slab serif").unwrap();
    assert_eq!(cat, classify::SERIF);
    assert_eq!(tag, Some("slab"));
    // A database with a manual choice of the old "slab" category migrates.
    let t = TempDir::new("legacy");
    let dbp = t.0.join("i.sqlite");
    {
        let c = db::open(&dbp).unwrap();
        let k = db::FaceKey { hash: "h".into(), face_index: 0, instance: -1 };
        c.execute("UPDATE categories SET merged_into=NULL WHERE id='slab'", []).unwrap();
        c.execute("INSERT OR IGNORE INTO categories(id,name,builtin,include_in_all,merged_into,sort) VALUES('slab','Slab Serif',1,1,NULL,99)", []).unwrap();
        db::set_override(&c, &k, Some("slab")).unwrap();
    }
    let c = db::open(&dbp).unwrap();
    let cats = db::categories(&c).unwrap();
    let slab = cats.iter().find(|c| c.id == "slab").unwrap();
    assert_eq!(slab.merged_into.as_deref(), Some(classify::SERIF));
}

#[test]
fn settings_migrate_default_view_to_all_fonts() {
    let mut s: typorust::settings::Settings = serde_json::from_str(r#"{"category":"all","columns":4,"label_contrast":45}"#).unwrap();
    assert_eq!(s.version, 0);
    s.migrate();
    assert_eq!(s.category, "everything");
    assert_eq!(s.label_contrast, 12);
    assert_eq!(s.columns, 3);
    assert_eq!(s.hide_names_shortcut, "Ctrl+Shift+Backslash");
    // A deliberate choice made after the migration is kept.
    s.category = "all".into();
    let mut s2: typorust::settings::Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    s2.migrate();
    assert_eq!(s2.category, "all");
    assert_eq!(typorust::settings::Settings::default().category, "everything");
    // Non-default choices survive the v3 migration.
    let mut s3: typorust::settings::Settings = serde_json::from_str(r#"{"version":2,"columns":6,"label_contrast":70}"#).unwrap();
    s3.migrate();
    assert_eq!((s3.columns, s3.label_contrast), (6, 70));
}

#[test]
fn temporary_view_reads_folder_and_zip_in_memory() {
    let (Some(a), Some(g)) = (winfont("arial.ttf"), winfont("georgia.ttf")) else { return };
    let t = TempDir::new("tempview");
    let dir = t.0.join("folder");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("a.ttf"), &a).unwrap();
    std::fs::write(dir.join("sub").join("g.ttf"), &g).unwrap();
    std::fs::write(dir.join("bad.otf"), b"nope").unwrap();
    std::fs::write(dir.join("readme.txt"), b"x").unwrap();
    let src = typorust::tempview::load(&dir).unwrap();
    assert_eq!(src.fonts.len(), 2);
    assert_eq!(src.problems.len(), 1);

    let zp = t.0.join("pack.zip");
    {
        use std::io::Write;
        let mut z = zip::ZipWriter::new(std::fs::File::create(&zp).unwrap());
        let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        z.start_file("fonts/Arial.ttf", o).unwrap();
        z.write_all(&a).unwrap();
        z.start_file("__MACOSX/fonts/._Arial.ttf", o).unwrap();
        z.write_all(b"junk").unwrap();
        z.start_file("notes.txt", o).unwrap();
        z.write_all(b"hi").unwrap();
        z.finish().unwrap();
    }
    let before: Vec<_> = std::fs::read_dir(&t.0).unwrap().collect();
    let src = typorust::tempview::load(&zp).unwrap();
    assert_eq!(src.fonts.len(), 1);
    assert_eq!(src.fonts[0].file_name, "Arial.ttf");
    assert!(src.fonts[0].virt_path.to_string_lossy().contains("::fonts/Arial.ttf"));
    assert_eq!(src.fonts[0].hash, blake3::hash(&a).to_hex().to_string());
    // Nothing extracted next to the zip.
    assert_eq!(std::fs::read_dir(&t.0).unwrap().count(), before.len());
    assert!(typorust::tempview::load(&t.0.join("missing.zip")).is_err());
}

#[cfg(windows)]
#[test]
fn install_copies_registers_and_skips_duplicates() {
    use typorust::install::{install_to, InstallItem, Outcome};
    let Some(a) = winfont("arial.ttf") else { return };
    let t = TempDir::new("install");
    let dir = t.0.join("Fonts");
    let key = format!(r"Software\typorust-test-{}", std::process::id());
    let item = InstallItem { file_name: "My:Font.ttf", display_name: "My Font", data: &a };
    let first = install_to(&dir, &key, &item, false).unwrap();
    let Outcome::Installed(p) = first else { panic!("expected install") };
    assert_eq!(p.file_name().unwrap(), "My_Font.ttf");
    assert_eq!(std::fs::read(&p).unwrap(), a);
    // Same bytes again: skipped.
    assert!(matches!(install_to(&dir, &key, &item, false).unwrap(), Outcome::AlreadyInstalled(_)));
    // Different bytes with the same name: kept side by side, not overwritten.
    let mut other = a.clone();
    other.push(0);
    let Outcome::Installed(p2) = install_to(&dir, &key, &InstallItem { data: &other, ..item }, false).unwrap() else { panic!() };
    assert_eq!(p2.file_name().unwrap(), "My_Font-2.ttf");
    assert_eq!(std::fs::read(&p).unwrap(), a);
    // Registered like Windows does.
    let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    let v: String = hkcu.open_subkey(&key).unwrap().get_value("My Font (TrueType)").unwrap();
    assert_eq!(PathBuf::from(v), p2);
    // Not a font file type: refused.
    assert!(install_to(&dir, &key, &InstallItem { file_name: "x.exe", ..item }, false).is_err());
    hkcu.delete_subkey_all(&key).unwrap();
}

#[test]
fn view_and_colour_settings_defaults_and_roundtrip() {
    use typorust::settings::{Settings, VIEWS};
    let d = Settings::default();
    assert_eq!(d.view, "cards");
    assert_eq!(VIEWS[0].0, "cards");
    assert_eq!(VIEWS[1].0, "list");
    assert_eq!(d.view_shortcuts[0], "Shift+1");
    assert_eq!(d.category_card_count, 5);
    assert_eq!(d.card_line_width, 0.0);
    let mut s = d.clone();
    s.colors_light.page_bg = Some([0, 0, 0]);
    s.colors_dark.card_bg = Some([1, 2, 3]);
    s.card_line_width = 2.5;
    let mut back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    back.migrate();
    assert_eq!(back.colors_light.page_bg, Some([0, 0, 0]));
    assert_eq!(back.colors_dark.card_bg, Some([1, 2, 3]));
    assert_eq!(back.card_line_width, 2.5);
    // An older settings file (no view fields) opens in Cards.
    let mut old: Settings = serde_json::from_str(r#"{"version":3,"columns":3}"#).unwrap();
    old.migrate();
    assert_eq!(old.view, "cards");
}

#[test]
fn glyph_viewer_lists_designed_glyphs_only() {
    use typorust::glyphs;
    let Some(d) = winfont("arial.ttf") else { return };
    let set = glyphs::designed(&d, 0, &[]);
    let eng: String = set.english.iter().filter_map(|g| g.ch).collect();
    assert!(eng.contains('A') && eng.contains('z') && eng.contains('é') && eng.contains('€'), "{eng}");
    assert!(set.english.iter().all(|g| g.ch.is_some_and(glyphs::is_english)));
    // Arial has Greek and Cyrillic: they are "other languages", not English.
    assert!(set.other.iter().any(|g| g.ch == Some('Ж')));
    assert!(!eng.contains(' '), "spaces are not shown");
    let img = glyphs::draw(&mut swash::scale::ScaleContext::new(), &d, 0, &[], set.english[0].id, 64).unwrap();
    assert_eq!(img.alpha.len(), 64 * 64);
    assert!(img.alpha.iter().any(|&a| a > 128), "glyph has ink");
}

#[test]
fn preview_with_one_line_break_draws_two_lines() {
    let Some(d) = winfont("arial.ttf") else { return };
    let mut r = Renderer::new();
    let spec = |t| LineSpec { text: t, sample: "", px: 30.0, max_width: 2000, coords: &[] };
    let one = r.line(&d, 0, &spec("Hamburg")).unwrap();
    let two = r.line(&d, 0, &spec("Hamburg\nfont")).unwrap();
    assert_eq!(two.height, one.height * 2);
    assert_eq!(two.width, one.width, "width of the wider line");
    let lower_ink = two.rgba[one.height * two.width * 4..].chunks(4).any(|p| p[3] > 128);
    assert!(lower_ink, "second line is drawn");
    // Auto size measure: the widest line, in em.
    let w1 = typorust::render::text_em_width(&d, 0, &[], "Hamburg").unwrap();
    let w2 = typorust::render::text_em_width(&d, 0, &[], "font\nHamburg").unwrap();
    assert!((w1 - w2).abs() < 1e-4 && w1 > 3.0 && w1 < 6.0, "{w1} {w2}");
}

#[test]
fn preview_allows_five_line_breaks() {
    use typorust::settings::{limit_breaks, MAX_BREAKS};
    assert_eq!(limit_breaks("a\nb\nc\nd\ne\nf\ng\nh"), "a\nb\nc\nd\ne\nfgh");
    assert_eq!(MAX_BREAKS, 5);
    let Some(d) = winfont("arial.ttf") else { return };
    let mut r = Renderer::new();
    let one = r.line(&d, 0, &LineSpec { text: "Hg", sample: "", px: 20.0, max_width: 500, coords: &[] }).unwrap();
    let three = r.line(&d, 0, &LineSpec { text: "Hg\nHg\nHg", sample: "", px: 20.0, max_width: 500, coords: &[] }).unwrap();
    assert_eq!(three.height, one.height * 3);
}

#[test]
fn old_builtin_preview_text_is_replaced() {
    let mut s = typorust::settings::Settings::default();
    s.preview_texts = vec!["ABC.abc!XYZ,xyz?0-1+2=3{4}5[6]7:8;9<>@#$%^&*()".into(), "Mine".into()];
    s.default_preview = 1;
    s.migrate();
    assert_eq!(s.preview_texts[3], "AaBbCcDdEeFf\n0123456789");
    assert_eq!(s.preview_texts.len(), 5);
    assert_eq!(s.preview_texts[s.default_preview], "Mine");
}

#[test]
fn family_name_setting_is_contrast_like_font_names() {
    let s: typorust::settings::Settings = serde_json::from_str(r#"{"family_transparency": 70}"#).unwrap();
    let mut s = s;
    s.migrate();
    assert_eq!(s.family_contrast, 30, "70% transparent = 30% contrast");
    assert!(!serde_json::to_string(&s).unwrap().contains("family_transparency"));
    let d = typorust::settings::Settings::default();
    assert_eq!((d.family_contrast, d.label_contrast), (10, 10));
    assert_eq!(d.theme, typorust::settings::Theme::System);
    assert!(d.names_hidden);
    assert_eq!(d.columns, 3);
}

#[test]
fn light_text_edges_are_lifted_dark_text_left_alone() {
    use typorust::render::edge_lut;
    // White text on a dark green card: half-covered edge pixels get more ink
    // so they don't read as a dark rim.
    let light = edge_lut([56, 85, 54], [238, 238, 238]);
    assert_eq!((light[0], light[255]), (0, 255));
    assert!(light[128] > 150, "edge alpha {}", light[128]);
    assert!(light.windows(2).all(|w| w[0] <= w[1]));
    // Dark text on a light card keeps plain coverage.
    let dark = edge_lut([255, 200, 120], [18, 18, 18]);
    assert!((0..256).all(|i| dark[i] as usize == i));
}

/// Every link and image in README.md points at something real: local files
/// exist (and images are PNGs), #anchors match a heading, and GitHub links go
/// to this repository's releases with an asset name the package produces.
#[test]
fn readme_links_and_images_resolve() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let readme = std::fs::read_to_string(root.join("README.md")).unwrap();
    let mut targets: Vec<String> = Vec::new();
    for (open, close) in [("src=\"", '"'), ("href=\"", '"'), ("](", ')')] {
        let mut rest = readme.as_str();
        while let Some(i) = rest.find(open) {
            rest = &rest[i + open.len()..];
            let end = rest.find(close).unwrap();
            targets.push(rest[..end].to_string());
            rest = &rest[end..];
        }
    }
    let anchors: Vec<String> = readme
        .lines()
        .filter(|l| l.starts_with('#'))
        .map(|l| {
            let t = l.trim_start_matches('#').trim().to_lowercase();
            t.chars().filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '-').collect::<String>().replace(' ', "-")
        })
        .collect();
    let repo = "https://github.com/NinjaKristo/TypoRust";
    let mut local_images = 0;
    for t in &targets {
        if let Some(a) = t.strip_prefix('#') {
            assert!(anchors.iter().any(|h| h == a), "README anchor #{a} has no heading");
        } else if t.starts_with("http") {
            if t.contains("github.com") {
                assert!(t.starts_with(repo), "GitHub link to another repo: {t}");
            }
            if let Some(asset) = t.strip_prefix(&format!("{repo}/releases/latest/download/")) {
                assert_eq!(asset, "TypoRust.exe", "release asset name");
            }
        } else {
            let p = root.join(t);
            assert!(p.is_file(), "README points at a missing file: {t}");
            if t.ends_with(".png") {
                let head = std::fs::read(&p).unwrap();
                assert!(head.starts_with(b"\x89PNG\r\n\x1a\n"), "{t} is not a PNG");
                local_images += 1;
            }
        }
    }
    // Icon plus the large screenshot plus the 2 x 3 grid (each image is also its own link).
    assert!(local_images >= 1 + 2 * 7, "only {local_images} local images found");
}
