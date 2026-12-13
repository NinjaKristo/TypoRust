//! Local persistent index (SQLite). Stores file identity, face metadata,
//! category assignments, manual overrides and classification provenance.

use crate::classify::{self, Origin};
use crate::fontmeta::FaceMeta;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Cache identity of a face: content hash + face index + named instance.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FaceKey {
    pub hash: String,
    pub face_index: u32,
    pub instance: i32,
}

impl FaceKey {
    pub fn short(&self) -> String {
        format!("{}#{}:{}", &self.hash[..12.min(self.hash.len())], self.face_index, self.instance)
    }
}

#[derive(Debug, Clone)]
pub struct AiResult {
    pub created: i64,
    pub status: String,
    pub category: String,
    pub tags: Vec<String>,
    pub confidence: f32,
    pub reason: String,
    pub model: String,
}

/// A face as the UI sees it.
#[derive(Debug, Clone)]
pub struct Face {
    pub key: FaceKey,
    pub meta: FaceMeta,
    /// All paths holding this exact content (deduplicated copies).
    pub paths: Vec<PathBuf>,
    pub origin: Origin,
    pub origin_evidence: String,
    pub rule_cat: String,
    pub rule_tags: Vec<String>,
    pub rule_reason: String,
    pub manual: Option<String>,
    pub ai: Option<AiResult>,
}

impl Face {
    pub fn path(&self) -> &Path {
        &self.paths[0]
    }
}

#[derive(Debug, Clone)]
pub struct Category {
    pub id: String,
    pub name: String,
    pub builtin: bool,
    pub include_in_all: bool,
    pub merged_into: Option<String>,
    pub sort: i64,
}

#[derive(Debug, Clone)]
pub struct FileRow {
    pub path: String,
    pub size: i64,
    pub mtime: i64,
    pub hash: String,
    pub status: String,
}

/// Version of the face-metadata extraction logic.
pub const META_VERSION: i64 = 5;

pub fn open(path: &Path) -> rusqlite::Result<Connection> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let c = Connection::open(path)?;
    c.busy_timeout(std::time::Duration::from_secs(5))?;
    c.execute_batch(
        r#"
        PRAGMA journal_mode=WAL;
        PRAGMA synchronous=NORMAL;
        CREATE TABLE IF NOT EXISTS files(
            path TEXT PRIMARY KEY, size INTEGER, mtime INTEGER, hash TEXT,
            origin TEXT, evidence TEXT, status TEXT, error TEXT, source TEXT);
        CREATE INDEX IF NOT EXISTS files_hash ON files(hash);
        CREATE TABLE IF NOT EXISTS faces(
            hash TEXT, face_index INTEGER, instance INTEGER, meta TEXT,
            rule_cat TEXT, rule_reason TEXT,
            PRIMARY KEY(hash, face_index, instance));
        CREATE TABLE IF NOT EXISTS overrides(
            hash TEXT, face_index INTEGER, instance INTEGER, category TEXT, updated INTEGER,
            PRIMARY KEY(hash, face_index, instance));
        CREATE TABLE IF NOT EXISTS categories(
            id TEXT PRIMARY KEY, name TEXT, builtin INTEGER, include_in_all INTEGER,
            merged_into TEXT, sort INTEGER);
        CREATE TABLE IF NOT EXISTS classifications(
            hash TEXT, face_index INTEGER, instance INTEGER, cache_key TEXT,
            model TEXT, status TEXT, category TEXT, tags TEXT, confidence REAL,
            reason TEXT, raw TEXT, created INTEGER,
            PRIMARY KEY(hash, face_index, instance, cache_key));
        "#,
    )?;
    // Face metadata is derived data: when its extraction logic changes,
    // drop it so the next scan re-reads fonts. Overrides and AI results are
    // keyed by content hash and survive.
    let v: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if v < META_VERSION {
        c.execute_batch(&format!("DELETE FROM faces; PRAGMA user_version={META_VERSION};"))?;
    }
    // Columns added after the first release.
    let _ = c.execute("ALTER TABLE faces ADD COLUMN rule_tags TEXT DEFAULT ''", []);
    for (i, (id, name, inc)) in classify::BUILTIN.iter().enumerate() {
        c.execute(
            "INSERT OR IGNORE INTO categories(id,name,builtin,include_in_all,merged_into,sort) VALUES(?1,?2,1,?3,NULL,?4)",
            params![id, name, *inc as i32, i as i64],
        )?;
        c.execute("UPDATE categories SET sort=?2 WHERE id=?1", params![id, i as i64])?;
    }
    // Renamed built-in labels (only if the user never renamed them).
    for (id, old, new) in [
        (classify::SCRIPT, "Script / Cursive", "Script & Handwritten"),
        (classify::DISPLAY, "Display / Decorative", "Display & Decorative"),
        (classify::REVIEW, "Unclassified / Needs Review", "Unclassified"),
    ] {
        c.execute("UPDATE categories SET name=?3 WHERE id=?1 AND name=?2", params![id, old, new])?;
    }
    // Former narrow categories are now broad category + tag: fold them in.
    for (old, broad, _tag) in classify::LEGACY {
        let exists: bool = c
            .query_row("SELECT 1 FROM categories WHERE id=?1 AND builtin=1 AND merged_into IS NULL", [old], |_| Ok(()))
            .optional()?
            .is_some();
        if exists {
            merge_category(&c, old, broad)?;
        }
    }
    Ok(c)
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn file_row(c: &Connection, path: &str) -> rusqlite::Result<Option<FileRow>> {
    c.query_row(
        "SELECT path,size,mtime,hash,status FROM files WHERE path=?1",
        [path],
        |r| {
            Ok(FileRow {
                path: r.get(0)?,
                size: r.get(1)?,
                mtime: r.get(2)?,
                hash: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                status: r.get(4)?,
            })
        },
    )
    .optional()
}

#[allow(clippy::too_many_arguments)]
pub fn upsert_file(
    c: &Connection,
    path: &str,
    size: i64,
    mtime: i64,
    hash: &str,
    origin: Origin,
    evidence: &str,
    status: &str,
    error: &str,
    source: &str,
) -> rusqlite::Result<()> {
    c.execute(
        "INSERT INTO files(path,size,mtime,hash,origin,evidence,status,error,source)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)
         ON CONFLICT(path) DO UPDATE SET size=?2,mtime=?3,hash=?4,origin=?5,evidence=?6,status=?7,error=?8,source=?9",
        params![path, size, mtime, hash, origin.as_str(), evidence, status, error, source],
    )?;
    Ok(())
}

pub fn has_faces(c: &Connection, hash: &str) -> rusqlite::Result<bool> {
    Ok(c
        .query_row("SELECT 1 FROM faces WHERE hash=?1 LIMIT 1", [hash], |_| Ok(()))
        .optional()?
        .is_some())
}

pub fn insert_face(c: &Connection, hash: &str, m: &FaceMeta) -> rusqlite::Result<()> {
    let rule = classify::rule_classify(m);
    c.execute(
        "INSERT OR REPLACE INTO faces(hash,face_index,instance,meta,rule_cat,rule_reason,rule_tags) VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![
            hash,
            m.face_index,
            m.instance,
            serde_json::to_string(m).unwrap_or_default(),
            rule.category,
            rule.reason,
            rule.tags.join(",")
        ],
    )?;
    Ok(())
}

/// Remove file rows for paths that no longer exist / were not seen.
pub fn prune_files(c: &Connection, keep: &std::collections::HashSet<String>) -> rusqlite::Result<usize> {
    let all: Vec<String> = {
        let mut st = c.prepare("SELECT path FROM files")?;
        let rows = st.query_map([], |r| r.get(0))?;
        rows.filter_map(Result::ok).collect()
    };
    let mut n = 0;
    for p in all {
        if !keep.contains(&p) {
            c.execute("DELETE FROM files WHERE path=?1", [&p])?;
            n += 1;
        }
    }
    Ok(n)
}

pub fn set_override(c: &Connection, k: &FaceKey, category: Option<&str>) -> rusqlite::Result<()> {
    match category {
        Some(cat) => c.execute(
            "INSERT OR REPLACE INTO overrides(hash,face_index,instance,category,updated) VALUES(?1,?2,?3,?4,?5)",
            params![k.hash, k.face_index, k.instance, cat, now()],
        )?,
        None => c.execute(
            "DELETE FROM overrides WHERE hash=?1 AND face_index=?2 AND instance=?3",
            params![k.hash, k.face_index, k.instance],
        )?,
    };
    Ok(())
}

pub fn categories(c: &Connection) -> rusqlite::Result<Vec<Category>> {
    let mut st = c.prepare(
        "SELECT id,name,builtin,include_in_all,merged_into,sort FROM categories ORDER BY sort, name",
    )?;
    let rows = st.query_map([], |r| {
        Ok(Category {
            id: r.get(0)?,
            name: r.get(1)?,
            builtin: r.get::<_, i32>(2)? != 0,
            include_in_all: r.get::<_, i32>(3)? != 0,
            merged_into: r.get(4)?,
            sort: r.get(5)?,
        })
    })?;
    rows.collect()
}

pub fn create_category(c: &Connection, name: &str) -> rusqlite::Result<String> {
    let base: String = name
        .to_lowercase()
        .chars()
        .map(|ch| if ch.is_alphanumeric() { ch } else { '-' })
        .collect();
    let mut id = format!("user-{base}");
    let mut i = 1;
    while c
        .query_row("SELECT 1 FROM categories WHERE id=?1", [&id], |_| Ok(()))
        .optional()?
        .is_some()
    {
        i += 1;
        id = format!("user-{base}-{i}");
    }
    c.execute(
        "INSERT INTO categories(id,name,builtin,include_in_all,merged_into,sort) VALUES(?1,?2,0,1,NULL,1000)",
        params![id, name],
    )?;
    Ok(id)
}

pub fn rename_category(c: &Connection, id: &str, name: &str) -> rusqlite::Result<()> {
    c.execute("UPDATE categories SET name=?2 WHERE id=?1", params![id, name])?;
    Ok(())
}

pub fn set_category_included(c: &Connection, id: &str, inc: bool) -> rusqlite::Result<()> {
    c.execute(
        "UPDATE categories SET include_in_all=?2 WHERE id=?1",
        params![id, inc as i32],
    )?;
    Ok(())
}

/// Merge `from` into `into`: manual overrides move over and `from` is
/// redirected so rule/AI results resolve to `into` as well.
pub fn merge_category(c: &Connection, from: &str, into: &str) -> rusqlite::Result<()> {
    if from == into {
        return Ok(());
    }
    c.execute(
        "UPDATE overrides SET category=?2 WHERE category=?1",
        params![from, into],
    )?;
    c.execute(
        "UPDATE categories SET merged_into=?2 WHERE id=?1",
        params![from, into],
    )?;
    // Anything that was merged into `from` follows along.
    c.execute(
        "UPDATE categories SET merged_into=?2 WHERE merged_into=?1",
        params![from, into],
    )?;
    Ok(())
}

pub fn save_classification(
    c: &Connection,
    k: &FaceKey,
    cache_key: &str,
    model: &str,
    status: &str,
    v: Option<&classify::VisionVerdict>,
    raw: &str,
) -> rusqlite::Result<()> {
    c.execute(
        "INSERT OR REPLACE INTO classifications(hash,face_index,instance,cache_key,model,status,category,tags,confidence,reason,raw,created)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
        params![
            k.hash,
            k.face_index,
            k.instance,
            cache_key,
            model,
            status,
            v.map(|v| v.primary_category.clone()).unwrap_or_default(),
            v.map(|v| v.style_tags.join(",")).unwrap_or_default(),
            v.map(|v| v.confidence).unwrap_or(0.0),
            v.map(|v| v.reason.clone()).unwrap_or_default(),
            raw.chars().take(4000).collect::<String>(),
            now()
        ],
    )?;
    Ok(())
}

pub fn has_classification(c: &Connection, k: &FaceKey, cache_key: &str) -> rusqlite::Result<bool> {
    Ok(c
        .query_row(
            "SELECT 1 FROM classifications WHERE hash=?1 AND face_index=?2 AND instance=?3 AND cache_key=?4 AND status IN ('ok','rejected')",
            params![k.hash, k.face_index, k.instance, cache_key],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Load the whole browsable model: every face with all its paths, origin,
/// rule result, manual override and newest AI result.
pub fn load_faces(c: &Connection) -> rusqlite::Result<Vec<Face>> {
    // Files by hash.
    let mut by_hash: HashMap<String, Vec<(PathBuf, Origin, String)>> = HashMap::new();
    {
        let mut st = c.prepare("SELECT path,hash,origin,evidence FROM files WHERE status='ok'")?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?.unwrap_or_default(),
            ))
        })?;
        for (p, h, o, e) in rows.flatten() {
            by_hash
                .entry(h)
                .or_default()
                .push((PathBuf::from(p), Origin::parse(&o), e));
        }
    }
    for v in by_hash.values_mut() {
        v.sort_by(|a, b| a.1.rank().cmp(&b.1.rank()).then(a.0.cmp(&b.0)));
    }
    let mut overrides: HashMap<FaceKey, String> = HashMap::new();
    {
        let mut st = c.prepare("SELECT hash,face_index,instance,category FROM overrides")?;
        let rows = st.query_map([], |r| {
            Ok((
                FaceKey { hash: r.get(0)?, face_index: r.get(1)?, instance: r.get(2)? },
                r.get::<_, String>(3)?,
            ))
        })?;
        for (k, cat) in rows.flatten() {
            overrides.insert(k, cat);
        }
    }
    let mut ai: HashMap<FaceKey, (i64, AiResult)> = HashMap::new();
    {
        let mut st = c.prepare(
            "SELECT hash,face_index,instance,status,category,tags,confidence,reason,model,created FROM classifications",
        )?;
        let rows = st.query_map([], |r| {
            Ok((
                FaceKey { hash: r.get(0)?, face_index: r.get(1)?, instance: r.get(2)? },
                AiResult {
                    created: r.get(9)?,
                    status: r.get(3)?,
                    category: r.get(4)?,
                    tags: r
                        .get::<_, String>(5)?
                        .split(',')
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                        .collect(),
                    confidence: r.get(6)?,
                    reason: r.get(7)?,
                    model: r.get(8)?,
                },
                r.get::<_, i64>(9)?,
            ))
        })?;
        for (k, res, t) in rows.flatten() {
            let newer = ai.get(&k).map(|(old, _)| t >= *old).unwrap_or(true);
            if newer {
                ai.insert(k, (t, res));
            }
        }
    }
    let mut out = Vec::new();
    let mut st = c.prepare("SELECT hash,face_index,instance,meta,rule_cat,rule_reason,COALESCE(rule_tags,'') FROM faces")?;
    let rows = st.query_map([], |r| {
        Ok((
            FaceKey { hash: r.get(0)?, face_index: r.get(1)?, instance: r.get(2)? },
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
        ))
    })?;
    for (key, meta, rule_cat, rule_reason, rule_tags) in rows.flatten() {
        let Some(files) = by_hash.get(&key.hash) else {
            continue;
        };
        let Ok(meta) = serde_json::from_str::<FaceMeta>(&meta) else {
            continue;
        };
        let (_, origin, evidence) = files[0].clone();
        out.push(Face {
            manual: overrides.get(&key).cloned(),
            ai: ai.remove(&key).map(|(_, a)| a),
            key,
            meta,
            paths: files.iter().map(|f| f.0.clone()).collect(),
            origin,
            origin_evidence: evidence,
            rule_cat,
            rule_tags: split_tags(&rule_tags),
            rule_reason,
        });
    }
    Ok(out)
}

pub fn split_tags(s: &str) -> Vec<String> {
    s.split(',').map(str::trim).filter(|t| !t.is_empty()).map(String::from).collect()
}

/// Mark the newest AI result of a typeface as rejected: it stays cached (so
/// the model is not asked again) but is never applied.
pub fn reject_ai(c: &Connection, k: &FaceKey) -> rusqlite::Result<()> {
    c.execute(
        "UPDATE classifications SET status='rejected' WHERE hash=?1 AND face_index=?2 AND instance=?3",
        params![k.hash, k.face_index, k.instance],
    )?;
    Ok(())
}

/// Delete every AI result for one typeface.
pub fn delete_ai(c: &Connection, k: &FaceKey) -> rusqlite::Result<()> {
    c.execute(
        "DELETE FROM classifications WHERE hash=?1 AND face_index=?2 AND instance=?3",
        params![k.hash, k.face_index, k.instance],
    )?;
    Ok(())
}

/// Delete all AI results. Manual assignments are untouched.
pub fn clear_ai(c: &Connection) -> rusqlite::Result<usize> {
    c.execute("DELETE FROM classifications", [])
}

/// Files that were found but could not be indexed (unsupported or invalid).
pub fn problem_files(c: &Connection) -> rusqlite::Result<Vec<(String, String, String)>> {
    let mut st = c.prepare(
        "SELECT path,status,COALESCE(error,'') FROM files WHERE status!='ok' ORDER BY status,path",
    )?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    rows.collect()
}
