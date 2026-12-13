//! Real-model batch test: classify N "needs review" faces, cancel midway,
//! then resume and confirm cached results are skipped.
//! Usage: batch_real <db> <ollama model> <n> <cancel_after_secs>
use std::sync::{mpsc::channel, Arc};
use typorust::{classify, db, vision};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dbp = std::path::PathBuf::from(&a[1]);
    let model = a[2].clone();
    let n: usize = a[3].parse().unwrap();
    let cancel_after: u64 = a[4].parse().unwrap();
    let conn = db::open(&dbp).unwrap();
    let faces = db::load_faces(&conn).unwrap();
    let items: Vec<vision::JobItem> = faces
        .iter()
        .filter(|f| f.rule_cat == classify::REVIEW && f.origin != typorust::classify::Origin::System && f.meta.latin_coverage >= 0.9)
        .take(n)
        .map(|f| vision::JobItem { key: f.key.clone(), path: f.path().to_path_buf(), coords: f.meta.coords.clone(), sample: f.meta.sample.clone(), latin_ok: true })
        .collect();
    println!("{} items", items.len());
    for round in 0..2 {
        let p = vision::Ollama { url: "http://127.0.0.1:11434".into(), model: model.clone() };
        let ctrl = Arc::new(vision::JobControl::default());
        if round == 0 && cancel_after > 0 {
            let c = ctrl.clone();
            std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_secs(cancel_after)); c.cancel.store(true, std::sync::atomic::Ordering::Relaxed); });
        }
        let (tx, rx) = channel();
        let items2 = items.clone();
        let dbp2 = dbp.clone();
        let h = std::thread::spawn(move || vision::run_batch(&dbp2, &p, &items2, false, &ctrl, &tx, &|| {}));
        for m in rx { if let vision::JobMsg::Finished { .. } = m { println!("round {round}: {m:?}"); } }
        h.join().unwrap();
    }
    let faces = db::load_faces(&conn).unwrap();
    let mut hist = std::collections::BTreeMap::new();
    for f in faces.iter().filter_map(|f| f.ai.as_ref()) {
        let k = if f.status == "ok" { format!("{} {}", f.category, if f.confidence >= 0.75 { "≥0.75" } else { "<0.75" }) } else { f.status.clone() };
        *hist.entry(k).or_insert(0) += 1;
    }
    println!("AI results: {hist:?}");
}
