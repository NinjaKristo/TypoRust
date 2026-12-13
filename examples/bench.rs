//! Reproducible index/filter/render benchmark.
//! Usage: bench <db path> [external folder ...]
//! Scans installed fonts plus the given folders (read-only), then times
//! index load, filtering and specimen rasterisation for every face.
use std::sync::{atomic::AtomicBool, Arc};
use std::time::Instant;
use typorust::{db, render::{FontStore, LineSpec, Renderer}, scan};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dbp = std::path::PathBuf::from(&a[1]);
    let folders: Vec<_> = a[2..].iter().map(std::path::PathBuf::from).collect();
    let t = Instant::now();
    let (files, new, probs) = scan::scan(&dbp, &folders, true, None, Arc::new(AtomicBool::new(false))).unwrap();
    println!("scan: {files} files, {new} new faces, {probs} not loadable: {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    let t = Instant::now();
    let (_, _, _) = scan::scan(&dbp, &folders, true, None, Arc::new(AtomicBool::new(false))).unwrap();
    println!("rescan (unchanged): {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    let conn = db::open(&dbp).unwrap();
    let t = Instant::now();
    let faces = db::load_faces(&conn).unwrap();
    println!("load index: {} faces in {:.0} ms", faces.len(), t.elapsed().as_secs_f64() * 1e3);
    let paths: usize = faces.iter().map(|f| f.paths.len()).sum();
    println!("dedup: {} faces backed by {} file paths", faces.len(), paths);
    let mut by_origin = std::collections::BTreeMap::new();
    for f in &faces { *by_origin.entry(f.origin.as_str()).or_insert(0) += 1; }
    println!("origins: {by_origin:?}");
    let mut by_cat = std::collections::BTreeMap::new();
    for f in &faces { *by_cat.entry(f.rule_cat.clone()).or_insert(0) += 1; }
    println!("rule categories: {by_cat:?}");
    for q in ["a", "sans", "bold italic", "zzzz"] {
        let t = Instant::now();
        let mut n = 0;
        for _ in 0..10 {
            n = faces.iter().filter(|f| {
                let hay = format!("{} {} {}", f.meta.family, f.meta.full_name, f.path().display()).to_lowercase();
                q.split_whitespace().all(|w| hay.contains(w))
            }).count();
        }
        println!("filter '{q}': {n} hits, {:.2} ms", t.elapsed().as_secs_f64() * 1e3 / 10.0);
    }
    let mut store = FontStore::new(384 << 20);
    let mut r = Renderer::new();
    let mut times = Vec::new();
    let mut missing = 0;
    let mut sample = 0;
    let t = Instant::now();
    for f in &faces {
        let t1 = Instant::now();
        let Some(d) = store.get(f.path()) else { continue };
        if let Some(img) = r.line(&d, f.key.face_index, &LineSpec { text: "The quick brown fox jumps over the lazy dog.", sample: &f.meta.sample, px: 42.0, max_width: 900, coords: &f.meta.coords }) {
            if !img.missing.is_empty() { missing += 1; }
            if img.used_sample { sample += 1; }
        }
        times.push(t1.elapsed().as_secs_f64() * 1e3);
    }
    times.sort_by(|a, b| a.total_cmp(b));
    let p = |q: f64| times[((times.len() as f64 - 1.0) * q) as usize];
    println!("render {} specimens @42px: total {:.0} ms, median {:.2} ms, p95 {:.2} ms, max {:.1} ms; {} with missing glyphs, {} glyph samples",
        times.len(), t.elapsed().as_secs_f64() * 1e3, p(0.5), p(0.95), p(1.0), missing, sample);
}
