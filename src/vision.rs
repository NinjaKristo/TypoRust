//! Optional local vision classification.
//!
//! Providers talk only to endpoints on this machine by default (Ollama,
//! LM Studio, or an explicitly configured OpenAI-compatible endpoint).
//! Nothing is downloaded; models already installed are discovered.

use crate::classify::{self, VisionVerdict};
use crate::db::{self, FaceKey};
use base64::Engine;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

pub const PROMPT_VERSION: u32 = 4;
pub const TAXONOMY_VERSION: u32 = 2;
pub const SPECIMEN_VERSION: u32 = 1;

pub fn prompt() -> String {
    format!(
        "Look at this typeface specimen (no font name is shown). \
First describe what you see: serifs (small feet at stroke ends)? thick slab serifs? equal-width letters? \
connected or handwritten strokes? rounded stroke ends? decorative effects? contrast between thick and thin strokes?\n\
Then answer with JSON only: {{\"observations\": string, \"primary_category\": one of {cats}, \
\"style_tags\": [every keyword from this list that clearly applies: {tags}], \"confidence\": 0..1}}\n\
Use few broad categories: slab serifs are \"serif\" with tag \"slab\"; rounded sans is \"sans\" with tag \"rounded\"; \
handwriting is \"script\" with tag \"handwritten\"; blackletter is \"display\" with tag \"blackletter\".",
        cats = classify::VISUAL_TAXONOMY.join(", "),
        tags = classify::STYLE_TAGS.join(", ")
    )
}

/// JSON schema used for Ollama structured outputs.
pub fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "observations": {"type": "string"},
            "primary_category": {"type": "string", "enum": classify::VISUAL_TAXONOMY},
            "style_tags": {"type": "array", "items": {"type": "string"}},
            "confidence": {"type": "number"},
        },
        "required": ["observations", "primary_category", "style_tags", "confidence"]
    })
}

/// Identity of a cached classification result.
pub fn cache_key(model_id: &str) -> String {
    let s = format!(
        "{model_id}|p{PROMPT_VERSION}|t{TAXONOMY_VERSION}|s{SPECIMEN_VERSION}|{}",
        prompt()
    );
    blake3::hash(s.as_bytes()).to_hex()[..24].to_string()
}

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .build()
        .into()
}

fn get_json(url: &str, timeout: Duration) -> Result<Value, String> {
    let mut r = agent(timeout).get(url).call().map_err(|e| format!("{url}: {e}"))?;
    let status = r.status().as_u16();
    let body = r.body_mut().read_to_string().map_err(|e| e.to_string())?;
    if status >= 400 {
        return Err(format!("{url}: HTTP {status}: {}", body.chars().take(200).collect::<String>()));
    }
    serde_json::from_str(&body).map_err(|e| format!("{url}: bad JSON: {e}"))
}

fn post_json(url: &str, body: &Value, timeout: Duration) -> Result<Value, String> {
    let mut r = agent(timeout)
        .post(url)
        .send_json(body)
        .map_err(|e| format!("{url}: {e}"))?;
    let status = r.status().as_u16();
    let text = r.body_mut().read_to_string().map_err(|e| e.to_string())?;
    if status >= 400 {
        return Err(format!("HTTP {status}: {}", text.chars().take(300).collect::<String>()));
    }
    serde_json::from_str(&text).map_err(|e| format!("bad JSON: {e}"))
}

/// Only allow loopback endpoints unless the user explicitly configured one.
pub fn is_local_url(url: &str) -> bool {
    let u = url.to_lowercase();
    let host = u
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .split(['/', ':'])
        .next()
        .unwrap_or("");
    matches!(host, "127.0.0.1" | "localhost" | "[::1]" | "::1")
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelInfo {
    pub provider: String,
    pub id: String,
    pub detail: String,
    pub size_bytes: u64,
}

/// A classification backend.
pub trait Provider: Send {
    fn model_id(&self) -> String;
    /// Send one PNG and return the model's raw text answer.
    fn ask(&self, png: &[u8]) -> Result<String, String>;
}

// ---------------------------------------------------------------- Ollama

pub struct Ollama {
    pub url: String,
    pub model: String,
}

/// List local Ollama models that report the "vision" capability.
pub fn discover_ollama(url: &str) -> Result<Vec<ModelInfo>, String> {
    let tags = get_json(&format!("{}/api/tags", url.trim_end_matches('/')), Duration::from_secs(4))?;
    let mut out = Vec::new();
    for m in tags["models"].as_array().cloned().unwrap_or_default() {
        let name = m["name"].as_str().unwrap_or_default().to_string();
        // Exclude cloud-proxied models.
        if m.get("remote_host").is_some_and(|v| !v.is_null())
            || name.ends_with("-cloud")
            || name.contains(":cloud")
        {
            continue;
        }
        let show = post_json(
            &format!("{}/api/show", url.trim_end_matches('/')),
            &json!({"model": name}),
            Duration::from_secs(10),
        );
        let Ok(show) = show else { continue };
        let caps: Vec<String> = show["capabilities"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            .unwrap_or_default();
        if caps.iter().any(|c| c == "vision") {
            out.push(ModelInfo {
                provider: "ollama".into(),
                detail: format!(
                    "{} {} · caps: {}",
                    show["details"]["parameter_size"].as_str().unwrap_or(""),
                    show["details"]["quantization_level"].as_str().unwrap_or(""),
                    caps.join(",")
                ),
                size_bytes: m["size"].as_u64().unwrap_or(0),
                id: name,
            });
        }
    }
    out.sort_by_key(|m| m.size_bytes);
    Ok(out)
}

impl Provider for Ollama {
    fn model_id(&self) -> String {
        format!("ollama:{}", self.model)
    }
    fn ask(&self, png: &[u8]) -> Result<String, String> {
        let b64 = base64::engine::general_purpose::STANDARD.encode(png);
        let url = format!("{}/api/chat", self.url.trim_end_matches('/'));
        let mut body = json!({
            "model": self.model,
            "stream": false,
            "think": false,
            "format": "json",
            "options": {"temperature": 0, "num_ctx": 4096},
            "keep_alive": "10m",
            "messages": [{"role": "user", "content": prompt(), "images": [b64]}]
        });
        let r = post_json(&url, &body, Duration::from_secs(300)).or_else(|e| {
            // Models without a thinking switch may reject "think".
            if e.contains("think") {
                body.as_object_mut().unwrap().remove("think");
                post_json(&url, &body, Duration::from_secs(300))
            } else {
                Err(e)
            }
        })?;
        if let Some(err) = r["error"].as_str() {
            return Err(err.to_string());
        }
        Ok(r["message"]["content"].as_str().unwrap_or_default().to_string())
    }
}

// ------------------------------------------------- LM Studio / OpenAI API

pub struct OpenAiCompat {
    pub url: String,
    pub model: String,
    pub tag: String,
}

/// LM Studio: list loaded/downloaded models and keep those it reports as
/// vision-language ("vlm"). Name-only guesses are never used; callers should
/// still confirm with [`test_provider`].
pub fn discover_lmstudio(url: &str) -> Result<Vec<ModelInfo>, String> {
    let base = url.trim_end_matches('/');
    let v = get_json(&format!("{base}/api/v0/models"), Duration::from_secs(4))?;
    let mut out = Vec::new();
    for m in v["data"].as_array().cloned().unwrap_or_default() {
        let ty = m["type"].as_str().unwrap_or("");
        let vision = ty == "vlm" || m["capabilities"].as_array().is_some_and(|a| a.iter().any(|c| c == "vision"));
        if vision {
            out.push(ModelInfo {
                provider: "lmstudio".into(),
                id: m["id"].as_str().unwrap_or_default().to_string(),
                detail: format!(
                    "{} {} · {}",
                    m["arch"].as_str().unwrap_or(""),
                    m["quantization"].as_str().unwrap_or(""),
                    m["state"].as_str().unwrap_or("")
                ),
                size_bytes: 0,
            });
        }
    }
    Ok(out)
}

impl Provider for OpenAiCompat {
    fn model_id(&self) -> String {
        format!("{}:{}", self.tag, self.model)
    }
    fn ask(&self, png: &[u8]) -> Result<String, String> {
        let b64 = base64::engine::general_purpose::STANDARD.encode(png);
        let base = self.url.trim_end_matches('/');
        let url = if base.ends_with("/v1") {
            format!("{base}/chat/completions")
        } else {
            format!("{base}/v1/chat/completions")
        };
        let body = json!({
            "model": self.model,
            "temperature": 0,
            "messages": [{"role": "user", "content": [
                {"type": "text", "text": prompt()},
                {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{b64}")}}
            ]}]
        });
        let r = post_json(&url, &body, Duration::from_secs(300))?;
        if let Some(err) = r["error"]["message"].as_str().or(r["error"].as_str()) {
            return Err(err.to_string());
        }
        Ok(r["choices"][0]["message"]["content"].as_str().unwrap_or_default().to_string())
    }
}

// ------------------------------------------------------------ Test fakes

/// Deterministic provider for automated tests.
pub struct FakeProvider {
    pub answers: std::sync::Mutex<Vec<Result<String, String>>>,
}

impl Provider for FakeProvider {
    fn model_id(&self) -> String {
        "fake:1".into()
    }
    fn ask(&self, _png: &[u8]) -> Result<String, String> {
        let mut a = self.answers.lock().unwrap();
        if a.is_empty() {
            Err("no more answers".into())
        } else {
            a.remove(0)
        }
    }
}

/// Build the configured provider, enforcing loopback-only for the built-ins.
pub fn make_provider(s: &crate::settings::VisionSettings) -> Result<Box<dyn Provider>, String> {
    if s.model.is_empty() {
        return Err("no model selected".into());
    }
    match s.provider.as_str() {
        "ollama" if is_local_url(&s.ollama_url) => Ok(Box::new(Ollama { url: s.ollama_url.clone(), model: s.model.clone() })),
        "lmstudio" if is_local_url(&s.lmstudio_url) => Ok(Box::new(OpenAiCompat {
            url: s.lmstudio_url.clone(),
            model: s.model.clone(),
            tag: "lmstudio".into(),
        })),
        "openai" if !s.openai_url.is_empty() => Ok(Box::new(OpenAiCompat {
            url: s.openai_url.clone(),
            model: s.model.clone(),
            tag: "openai".into(),
        })),
        "ollama" | "lmstudio" => Err("endpoint must be on this machine (localhost)".into()),
        _ => Err("no provider configured (No-AI mode)".into()),
    }
}

/// Send a real image and require a schema-valid answer.
pub fn test_provider(p: &dyn Provider, png: &[u8]) -> Result<(VisionVerdict, Duration), String> {
    let t0 = std::time::Instant::now();
    let raw = p.ask(png)?;
    let v = classify::validate_verdict(&raw).map_err(|e| format!("{e}; raw: {}", raw.chars().take(200).collect::<String>()))?;
    Ok((v, t0.elapsed()))
}

// ----------------------------------------------------------------- Queue

#[derive(Debug, Clone)]
pub struct JobItem {
    pub key: FaceKey,
    pub path: PathBuf,
    pub coords: Vec<i16>,
    pub sample: String,
    pub latin_ok: bool,
}

#[derive(Default)]
pub struct JobControl {
    pub paused: AtomicBool,
    pub cancel: AtomicBool,
}

#[derive(Debug, Clone)]
pub enum JobMsg {
    Progress { done: usize, total: usize, ok: usize, failed: usize, skipped: usize, last: String },
    Finished { done: usize, ok: usize, failed: usize, skipped: usize, cancelled: bool, secs: f32 },
}

/// Run a batch on the current thread (call from a worker thread).
/// One inference at a time; already-cached successes are skipped unless
/// `force` is set. Failures are stored with status "error"/"invalid" so
/// they can be retried.
pub fn run_batch(
    db_path: &std::path::Path,
    provider: &dyn Provider,
    items: &[JobItem],
    force: bool,
    ctrl: &JobControl,
    tx: &Sender<JobMsg>,
    notify: &dyn Fn(),
) {
    let t0 = std::time::Instant::now();
    let Ok(conn) = db::open(db_path) else { return };
    let model = provider.model_id();
    let ck = cache_key(&model);
    let (mut ok, mut failed, mut skipped, mut done) = (0, 0, 0, 0);
    let mut cancelled = false;
    for it in items {
        while ctrl.paused.load(Ordering::Relaxed) && !ctrl.cancel.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(150));
        }
        if ctrl.cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        done += 1;
        if !force && db::has_classification(&conn, &it.key, &ck).unwrap_or(false) {
            skipped += 1;
            continue;
        }
        let png = std::fs::read(&it.path)
            .ok()
            .and_then(|d| crate::render::specimen_png(&d, it.key.face_index, &it.coords, &it.sample, it.latin_ok));
        let last;
        match png {
            None => {
                failed += 1;
                let _ = db::save_classification(&conn, &it.key, &ck, &model, "error", None, "could not render specimen");
                last = format!("{}: render failed", it.key.short());
            }
            Some(png) => match provider.ask(&png) {
                Err(e) => {
                    failed += 1;
                    let _ = db::save_classification(&conn, &it.key, &ck, &model, "error", None, &e);
                    last = format!("{}: {e}", it.key.short());
                }
                Ok(raw) => match classify::validate_verdict(&raw) {
                    Ok(v) => {
                        ok += 1;
                        let _ = db::save_classification(&conn, &it.key, &ck, &model, "ok", Some(&v), &raw);
                        last = format!("{} → {} ({:.2})", it.key.short(), v.primary_category, v.confidence);
                    }
                    Err(e) => {
                        failed += 1;
                        let _ = db::save_classification(&conn, &it.key, &ck, &model, "invalid", None, &raw);
                        last = format!("{}: invalid ({e})", it.key.short());
                    }
                },
            },
        }
        let _ = tx.send(JobMsg::Progress { done, total: items.len(), ok, failed, skipped, last });
        notify();
    }
    let _ = tx.send(JobMsg::Finished { done, ok, failed, skipped, cancelled, secs: t0.elapsed().as_secs_f32() });
    notify();
}
