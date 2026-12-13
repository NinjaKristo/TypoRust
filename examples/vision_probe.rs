//! Discover local vision models and run real image inference on a few faces.
//! Usage: cargo run --release --example vision_probe -- [model] [n] [db]
use typorust::{classify, db, render, vision};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let url = "http://127.0.0.1:11434";
    let t = std::time::Instant::now();
    match vision::discover_ollama(url) {
        Ok(ms) => {
            println!("ollama discovery {} ms", t.elapsed().as_millis());
            for m in &ms {
                println!("  vision: {} ({:.1} GB) {}", m.id, m.size_bytes as f64 / 1e9, m.detail);
            }
        }
        Err(e) => println!("ollama: {e}"),
    }
    match vision::discover_lmstudio("http://127.0.0.1:1234") {
        Ok(ms) => println!("lmstudio: {} vision models", ms.len()),
        Err(e) => println!("lmstudio: {e}"),
    }
    let Some(model) = args.get(1) else { return };
    let n: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(6);
    let dbp = args.get(3).cloned().unwrap_or_else(|| typorust::settings::data_dir().join("index.sqlite").display().to_string());
    let conn = db::open(std::path::Path::new(&dbp)).unwrap();
    let faces = db::load_faces(&conn).unwrap();
    let p = vision::Ollama { url: url.into(), model: model.clone() };
    // Manually labeled reference set (system fonts; acceptable answers per face).
    let labeled: &[(&str, &[&str])] = &[
        ("Georgia", &["serif"]), ("Arial", &["sans"]), ("Consolas", &["mono"]),
        ("Segoe Script", &["script", "hand"]), ("Courier New", &["mono", "slab"]),
        ("Impact", &["sans", "display"]), ("Ink Free", &["hand"]), ("Times New Roman", &["serif"]),
        ("Comic Sans MS", &["hand", "sans", "display"]), ("Verdana", &["sans"]),
        ("Cascadia Mono", &["mono"]), ("Gabriola", &["script", "display"]),
        ("Palatino Linotype", &["serif"]), ("Lucida Console", &["mono"]), ("Bahnschrift", &["sans"]),
        ("Sitka Text", &["serif"]), ("Segoe Print", &["hand"]), ("Trebuchet MS", &["sans"]),
        ("Cambria", &["serif"]), ("Tahoma", &["sans"]),
    ];
    let (mut right, mut total, mut secs) = (0, 0, 0.0f32);
    let mut done = 0;
    for (name, ok) in labeled {
        if done >= n { break; }
        let Some(f) = faces.iter().find(|f| f.meta.family == *name && !f.meta.italic && f.meta.weight == 400)
            .or_else(|| faces.iter().find(|f| f.meta.family == *name)) else { continue };
        let data = std::fs::read(f.path()).unwrap();
        let png = render::specimen_png(&data, f.key.face_index, &f.meta.coords, &f.meta.sample, f.meta.latin_coverage >= 0.9).unwrap();
        let t = std::time::Instant::now();
        total += 1;
        match vision::test_provider(&p, &png) {
            Ok((v, d)) => {
                let good = ok.contains(&v.primary_category.as_str());
                if good { right += 1; }
                secs += d.as_secs_f32();
                println!("{} {:<22} -> {:<8} conf {:.2} [{:.1}s]", if good {"OK "} else {"BAD"}, name, v.primary_category, v.confidence, d.as_secs_f32());
            }
            Err(e) => println!("ERR {:<22} -> {e} [{:.1}s]", name, t.elapsed().as_secs_f32()),
        }
        let _ = classify::VISUAL_TAXONOMY;
        done += 1;
    }
    println!("MODEL {model}: {right}/{total} correct, mean {:.1}s/image", secs / total.max(1) as f32);
}
