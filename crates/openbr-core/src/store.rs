//! The daemon's store: identities, faces, galleries, models, reviews, jobs
//! and the audit log, in one SQLite database.
//!
//! Faces keep their aligned 112x112 crop (PNG), so they can be embedded
//! again by a new recognizer without the original images. Embeddings are
//! kept per face and recognizer.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use openbr_api as api;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::{Value, json};

use crate::calibrate::Calibration;
use crate::embedding::Embedding;
use crate::recognize::{CandidateSet, Thresholds};
use crate::util::{new_id, now_ms, rfc3339};
use crate::{Error, Result};

/// The schema version this build creates and reads.
pub const SCHEMA_VERSION: i64 = 1;
/// Longest name, label or tag accepted, in bytes.
pub const MAX_TEXT: usize = 256;
/// Most results a list returns.
pub const MAX_LIMIT: u64 = 1000;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS models (
    id TEXT PRIMARY KEY, role TEXT NOT NULL, name TEXT NOT NULL, version TEXT NOT NULL,
    license TEXT NOT NULL, source TEXT NOT NULL, url TEXT NOT NULL, sha256 TEXT NOT NULL,
    file TEXT NOT NULL, active INTEGER NOT NULL DEFAULT 0,
    created INTEGER NOT NULL, updated INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS identities (
    id TEXT PRIMARY KEY, name TEXT NOT NULL, external_id TEXT UNIQUE,
    metadata TEXT NOT NULL DEFAULT '{}', tags TEXT NOT NULL DEFAULT '[]',
    created INTEGER NOT NULL, updated INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS identities_name ON identities(name);
CREATE TABLE IF NOT EXISTS sources (
    id TEXT PRIMARY KEY, sha256 TEXT NOT NULL UNIQUE, mime TEXT NOT NULL,
    data BLOB NOT NULL, created INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS faces (
    id TEXT PRIMARY KEY,
    identity_id TEXT REFERENCES identities(id) ON DELETE SET NULL,
    source_kind TEXT NOT NULL, source_name TEXT NOT NULL,
    source_id TEXT REFERENCES sources(id) ON DELETE SET NULL,
    frame INTEGER, timestamp_ms INTEGER,
    detection TEXT NOT NULL, quality REAL NOT NULL, crop BLOB NOT NULL,
    outlier INTEGER NOT NULL DEFAULT 0, track TEXT,
    created INTEGER NOT NULL, updated INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS faces_identity ON faces(identity_id);
CREATE TABLE IF NOT EXISTS embeddings (
    face_id TEXT NOT NULL REFERENCES faces(id) ON DELETE CASCADE,
    model_id TEXT NOT NULL, vector BLOB NOT NULL,
    PRIMARY KEY (face_id, model_id));
CREATE INDEX IF NOT EXISTS embeddings_model ON embeddings(model_id);
CREATE TABLE IF NOT EXISTS prototypes (
    identity_id TEXT NOT NULL REFERENCES identities(id) ON DELETE CASCADE,
    model_id TEXT NOT NULL, vector BLOB NOT NULL, faces INTEGER NOT NULL,
    updated INTEGER NOT NULL, PRIMARY KEY (identity_id, model_id));
CREATE TABLE IF NOT EXISTS galleries (
    id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE, description TEXT NOT NULL DEFAULT '',
    thresholds TEXT, thresholds_model TEXT, calibration TEXT,
    created INTEGER NOT NULL, updated INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS gallery_members (
    gallery_id TEXT NOT NULL REFERENCES galleries(id) ON DELETE CASCADE,
    identity_id TEXT NOT NULL REFERENCES identities(id) ON DELETE CASCADE,
    added INTEGER NOT NULL, PRIMARY KEY (gallery_id, identity_id));
CREATE TABLE IF NOT EXISTS reviews (
    id TEXT PRIMARY KEY,
    face_id TEXT NOT NULL REFERENCES faces(id) ON DELETE CASCADE,
    identity_id TEXT NOT NULL REFERENCES identities(id) ON DELETE CASCADE,
    decision TEXT NOT NULL, score REAL, operator TEXT NOT NULL, note TEXT NOT NULL,
    created INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS jobs (
    id TEXT PRIMARY KEY, kind TEXT NOT NULL, state TEXT NOT NULL, progress REAL,
    message TEXT NOT NULL DEFAULT '', params TEXT NOT NULL, result TEXT, error TEXT,
    client TEXT NOT NULL DEFAULT '', created INTEGER NOT NULL, updated INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS job_events (
    job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL, event TEXT NOT NULL, PRIMARY KEY (job_id, seq));
CREATE TABLE IF NOT EXISTS audit (
    seq INTEGER PRIMARY KEY AUTOINCREMENT, time INTEGER NOT NULL,
    client TEXT NOT NULL, operator TEXT NOT NULL, uid INTEGER, pid INTEGER,
    action TEXT NOT NULL, target TEXT NOT NULL, source TEXT NOT NULL, detail TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS audit_action ON audit(action);
"#;

fn db(e: rusqlite::Error) -> Error {
    match e {
        rusqlite::Error::SqliteFailure(f, msg)
            if f.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            Error::Exists(msg.unwrap_or_else(|| "record".into()))
        }
        other => Error::Inference(format!("database: {other}")),
    }
}

fn check_text(what: &str, s: &str, allow_empty: bool) -> Result<()> {
    if (!allow_empty && s.trim().is_empty())
        || s.len() > MAX_TEXT
        || s.chars().any(char::is_control)
    {
        return Err(Error::Invalid(format!(
            "{what} must be 1 to {MAX_TEXT} bytes without control characters"
        )));
    }
    Ok(())
}

fn check_metadata(v: &Value) -> Result<String> {
    if !v.is_object() {
        return Err(Error::Invalid("metadata must be a JSON object".into()));
    }
    let s = v.to_string();
    if s.len() > 64 * 1024 {
        return Err(Error::Invalid("metadata is larger than 64 KiB".into()));
    }
    Ok(s)
}

fn check_tags(tags: &[String]) -> Result<String> {
    if tags.len() > 64 {
        return Err(Error::Invalid("at most 64 tags".into()));
    }
    for t in tags {
        check_text("tag", t, false)?;
    }
    let mut t = tags.to_vec();
    t.sort();
    t.dedup();
    Ok(serde_json::to_string(&t).unwrap_or_else(|_| "[]".into()))
}

/// Checks a gallery name: 1 to 64 ASCII letters, digits, `_`, `-` or `.`,
/// starting with a letter, digit or `_`.
///
/// ```
/// use openbr_core::store::validate_gallery_name;
/// assert!(validate_gallery_name("watchlist-1").is_ok());
/// assert!(validate_gallery_name("../x").is_err());
/// ```
pub fn validate_gallery_name(name: &str) -> Result<()> {
    let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.');
    let first = name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    if name.is_empty() || name.len() > 64 || !first || !name.chars().all(ok) {
        return Err(Error::Invalid(format!(
            "invalid gallery name {name:?}: use 1 to 64 letters, digits, '_', '-' or '.'"
        )));
    }
    Ok(())
}

fn vec_to_blob(e: &Embedding) -> Vec<u8> {
    e.as_slice().iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn blob_to_vec(b: &[u8]) -> Option<Embedding> {
    if b.is_empty() || b.len() % 4 != 0 {
        return None;
    }
    let v: Vec<f32> = b
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    if v.iter().any(|x| !x.is_finite()) {
        return None;
    }
    Some(Embedding::from_normalized(v))
}

fn clamp_limit(limit: Option<u64>, default: u64) -> u64 {
    limit.unwrap_or(default).clamp(1, MAX_LIMIT)
}

/// A model to put in the registry.
#[derive(Debug, Clone)]
pub struct ModelSeed {
    /// `<name>-<version>`.
    pub id: String,
    /// `detector` or `recognizer`.
    pub role: String,
    /// Name.
    pub name: String,
    /// Version.
    pub version: String,
    /// SPDX license.
    pub license: String,
    /// Project page.
    pub source: String,
    /// Pinned URL.
    pub url: String,
    /// SHA-256.
    pub sha256: String,
    /// File name.
    pub file: String,
}

/// A face to store.
#[derive(Debug, Clone)]
pub struct NewFace<'a> {
    /// Identity to link to.
    pub identity_id: Option<&'a str>,
    /// `image` or `video`.
    pub source_kind: &'a str,
    /// File name, path or URL.
    pub source_name: &'a str,
    /// Stored source image or frame, from [`Store::put_source`].
    pub source_id: Option<&'a str>,
    /// Frame index (video).
    pub frame: Option<u64>,
    /// Milliseconds from the start (video).
    pub timestamp_ms: Option<u64>,
    /// The detection.
    pub detection: &'a api::DetectedFace,
    /// Quality score.
    pub quality: f32,
    /// Aligned crop, PNG.
    pub crop_png: &'a [u8],
    /// Video track (`job/track`).
    pub track: Option<&'a str>,
    /// Recognizer that made `embedding`.
    pub model: &'a str,
    /// The embedding.
    pub embedding: &'a Embedding,
}

/// An identity's name and ids, as attached to search candidates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityRef {
    /// Identity id.
    pub id: String,
    /// Name.
    pub name: String,
    /// External id.
    pub external_id: Option<String>,
}

/// An audit record to write.
#[derive(Debug, Clone, Default)]
pub struct AuditRecord {
    /// Client name.
    pub client: String,
    /// Operator.
    pub operator: String,
    /// Peer uid.
    pub uid: Option<u32>,
    /// Peer pid.
    pub pid: Option<i32>,
    /// Action.
    pub action: String,
    /// Target record.
    pub target: String,
    /// Input source.
    pub source: String,
    /// Details.
    pub detail: Value,
}

/// The store. All methods take `&self`; a mutex serializes access.
#[derive(Debug)]
pub struct Store {
    conn: Mutex<Connection>,
}

impl Store {
    /// Opens or creates the database at `path`.
    pub fn open(path: &Path) -> Result<Store> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
        }
        let conn = Connection::open(path).map_err(db)?;
        Self::init(conn)
    }

    /// An in-memory store, for tests.
    pub fn open_in_memory() -> Result<Store> {
        Self::init(Connection::open_in_memory().map_err(db)?)
    }

    fn init(conn: Connection) -> Result<Store> {
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(db)?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA synchronous=NORMAL;",
        )
        .map_err(db)?;
        conn.execute_batch(SCHEMA).map_err(db)?;
        let version: Option<String> = conn
            .query_row(
                "SELECT value FROM meta WHERE key='schema_version'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(db)?;
        match version {
            None => {
                conn.execute(
                    "INSERT INTO meta(key, value) VALUES('schema_version', ?1)",
                    [SCHEMA_VERSION.to_string()],
                )
                .map_err(db)?;
            }
            Some(v) if v == SCHEMA_VERSION.to_string() => {}
            Some(v) => {
                return Err(Error::Format(format!(
                    "store schema version {v}, this build reads version {SCHEMA_VERSION}"
                )));
            }
        }
        Ok(Store {
            conn: Mutex::new(conn),
        })
    }

    fn c(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
    }

    // ---- models ----

    /// Adds models to the registry (existing ids are updated, keeping their
    /// active flag). The first model of each role becomes active if none is.
    pub fn seed_models(&self, seeds: &[ModelSeed]) -> Result<()> {
        let c = self.c();
        let now = now_ms();
        for m in seeds {
            c.execute(
                "INSERT INTO models(id, role, name, version, license, source, url, sha256, file, active, created, updated)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,0,?10,?10)
                 ON CONFLICT(id) DO UPDATE SET role=?2, name=?3, version=?4, license=?5, source=?6, url=?7,
                 sha256=?8, file=?9, updated=?10",
                params![m.id, m.role, m.name, m.version, m.license, m.source, m.url, m.sha256, m.file, now],
            )
            .map_err(db)?;
        }
        for role in ["detector", "recognizer"] {
            let active: i64 = c
                .query_row(
                    "SELECT COUNT(*) FROM models WHERE role=?1 AND active=1",
                    [role],
                    |r| r.get(0),
                )
                .map_err(db)?;
            if active == 0 {
                c.execute(
                    "UPDATE models SET active=1 WHERE id=(SELECT id FROM models WHERE role=?1 ORDER BY created, id LIMIT 1)",
                    [role],
                )
                .map_err(db)?;
            }
        }
        Ok(())
    }

    /// The registry; `present` says whether a model file is on disk.
    pub fn models(&self, present: &dyn Fn(&str) -> bool) -> Result<Vec<api::Model>> {
        let c = self.c();
        let mut st = c
            .prepare("SELECT id, role, name, version, license, source, url, sha256, file, active FROM models ORDER BY role, id")
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                let file: String = r.get(8)?;
                Ok(api::Model {
                    id: r.get(0)?,
                    role: r.get(1)?,
                    name: r.get(2)?,
                    version: r.get(3)?,
                    license: r.get(4)?,
                    source: r.get(5)?,
                    url: r.get(6)?,
                    sha256: r.get(7)?,
                    present: false,
                    file,
                    active: r.get::<_, i64>(9)? != 0,
                })
            })
            .map_err(db)?;
        let mut out = Vec::new();
        for m in rows {
            let mut m = m.map_err(db)?;
            m.present = present(&m.file);
            out.push(m);
        }
        Ok(out)
    }

    /// The active model id for a role.
    pub fn active_model(&self, role: &str) -> Result<Option<String>> {
        self.c()
            .query_row(
                "SELECT id FROM models WHERE role=?1 AND active=1",
                [role],
                |r| r.get(0),
            )
            .optional()
            .map_err(db)
    }

    /// Makes a model the active one for its role; returns its role.
    pub fn activate_model(&self, id: &str) -> Result<String> {
        let mut c = self.c();
        let tx = c.transaction().map_err(db)?;
        let role: String = tx
            .query_row("SELECT role FROM models WHERE id=?1", [id], |r| r.get(0))
            .optional()
            .map_err(db)?
            .ok_or_else(|| Error::NotFound(format!("model {id}")))?;
        let now = now_ms();
        tx.execute(
            "UPDATE models SET active=0, updated=?2 WHERE role=?1 AND active=1",
            params![role, now],
        )
        .map_err(db)?;
        tx.execute(
            "UPDATE models SET active=1, updated=?2 WHERE id=?1",
            params![id, now],
        )
        .map_err(db)?;
        tx.commit().map_err(db)?;
        Ok(role)
    }

    // ---- identities ----

    fn identity_row(c: &Connection, id: &str) -> Result<api::Identity> {
        let row = c
            .query_row(
                "SELECT id, name, external_id, metadata, tags, created, updated,
                 (SELECT COUNT(*) FROM faces WHERE identity_id=identities.id)
                 FROM identities WHERE id=?1",
                [id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, i64>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, i64>(7)?,
                    ))
                },
            )
            .optional()
            .map_err(db)?
            .ok_or_else(|| Error::NotFound(format!("identity {id}")))?;
        let mut st = c
            .prepare(
                "SELECT g.name FROM galleries g JOIN gallery_members m ON m.gallery_id=g.id
                 WHERE m.identity_id=?1 ORDER BY g.name",
            )
            .map_err(db)?;
        let galleries = st
            .query_map([id], |r| r.get::<_, String>(0))
            .map_err(db)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(db)?;
        Ok(api::Identity {
            id: row.0,
            name: row.1,
            external_id: row.2,
            metadata: serde_json::from_str(&row.3).unwrap_or_else(|_| json!({})),
            tags: serde_json::from_str(&row.4).unwrap_or_default(),
            galleries,
            faces: row.7 as u64,
            created: rfc3339(row.5),
            updated: rfc3339(row.6),
        })
    }

    /// An identity by id.
    pub fn identity(&self, id: &str) -> Result<api::Identity> {
        Self::identity_row(&self.c(), id)
    }

    /// Creates an identity, adding it to the named galleries (created if
    /// missing).
    pub fn create_identity(&self, req: &api::NewIdentity) -> Result<api::Identity> {
        check_text("name", &req.name, false)?;
        if let Some(x) = &req.external_id {
            check_text("external_id", x, false)?;
        }
        let metadata = check_metadata(&req.metadata)?;
        let tags = check_tags(&req.tags)?;
        let id = new_id("idn");
        {
            let mut c = self.c();
            let tx = c.transaction().map_err(db)?;
            let now = now_ms();
            tx.execute(
                "INSERT INTO identities(id, name, external_id, metadata, tags, created, updated) VALUES(?1,?2,?3,?4,?5,?6,?6)",
                params![id, req.name.trim(), req.external_id, metadata, tags, now],
            )
            .map_err(|e| match db(e) {
                Error::Exists(_) => Error::Exists(format!("an identity with external id {:?}", req.external_id)),
                other => other,
            })?;
            for g in &req.galleries {
                let gid = Self::gallery_id_or_create(&tx, g)?;
                tx.execute(
                    "INSERT OR IGNORE INTO gallery_members(gallery_id, identity_id, added) VALUES(?1,?2,?3)",
                    params![gid, id, now],
                )
                .map_err(db)?;
            }
            tx.commit().map_err(db)?;
        }
        self.identity(&id)
    }

    /// Identities whose name, external id or tags contain `q`
    /// (case-insensitive), optionally only members of `gallery`.
    pub fn identities(
        &self,
        q: Option<&str>,
        gallery: Option<&str>,
        limit: Option<u64>,
        offset: Option<u64>,
    ) -> Result<api::Page<api::Identity>> {
        let c = self.c();
        let gid = match gallery {
            Some(g) => Some(Self::gallery_id(&c, g)?),
            None => None,
        };
        let pattern = q.map(|q| {
            format!(
                "%{}%",
                q.replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_")
            )
        });
        let filter = "(?1 IS NULL OR name LIKE ?1 ESCAPE '\\' OR external_id LIKE ?1 ESCAPE '\\' OR tags LIKE ?1 ESCAPE '\\')
             AND (?2 IS NULL OR id IN (SELECT identity_id FROM gallery_members WHERE gallery_id=?2))";
        let total: i64 = c
            .query_row(
                &format!("SELECT COUNT(*) FROM identities WHERE {filter}"),
                params![pattern, gid],
                |r| r.get(0),
            )
            .map_err(db)?;
        let limit = clamp_limit(limit, 100);
        let offset = offset.unwrap_or(0);
        let ids: Vec<String> = {
            let mut st = c
                .prepare(&format!(
                    "SELECT id FROM identities WHERE {filter} ORDER BY name COLLATE NOCASE, id LIMIT ?3 OFFSET ?4"
                ))
                .map_err(db)?;
            st.query_map(params![pattern, gid, limit as i64, offset as i64], |r| {
                r.get(0)
            })
            .map_err(db)?
            .collect::<rusqlite::Result<_>>()
            .map_err(db)?
        };
        let items = ids
            .iter()
            .map(|id| Self::identity_row(&c, id))
            .collect::<Result<_>>()?;
        Ok(api::Page {
            items,
            total: total as u64,
            offset,
        })
    }

    /// Applies a patch to an identity.
    pub fn update_identity(&self, id: &str, p: &api::IdentityPatch) -> Result<api::Identity> {
        {
            let mut c = self.c();
            let tx = c.transaction().map_err(db)?;
            Self::identity_row(&tx, id)?;
            let now = now_ms();
            if let Some(name) = &p.name {
                check_text("name", name, false)?;
                tx.execute(
                    "UPDATE identities SET name=?2 WHERE id=?1",
                    params![id, name.trim()],
                )
                .map_err(db)?;
            }
            if let Some(x) = &p.external_id {
                let x = if x.is_empty() {
                    None
                } else {
                    check_text("external_id", x, false)?;
                    Some(x.as_str())
                };
                tx.execute(
                    "UPDATE identities SET external_id=?2 WHERE id=?1",
                    params![id, x],
                )
                .map_err(|e| match db(e) {
                    Error::Exists(_) => {
                        Error::Exists(format!("an identity with external id {x:?}"))
                    }
                    other => other,
                })?;
            }
            if let Some(m) = &p.metadata {
                let m = check_metadata(m)?;
                tx.execute(
                    "UPDATE identities SET metadata=?2 WHERE id=?1",
                    params![id, m],
                )
                .map_err(db)?;
            }
            if let Some(t) = &p.tags {
                let t = check_tags(t)?;
                tx.execute("UPDATE identities SET tags=?2 WHERE id=?1", params![id, t])
                    .map_err(db)?;
            }
            tx.execute(
                "UPDATE identities SET updated=?2 WHERE id=?1",
                params![id, now],
            )
            .map_err(db)?;
            tx.commit().map_err(db)?;
        }
        self.identity(id)
    }

    /// Deletes an identity; its faces become unassigned. Returns it as it was.
    pub fn delete_identity(&self, id: &str) -> Result<api::Identity> {
        let c = self.c();
        let before = Self::identity_row(&c, id)?;
        c.execute(
            "UPDATE faces SET identity_id=NULL, updated=?2 WHERE identity_id=?1",
            params![id, now_ms()],
        )
        .map_err(db)?;
        c.execute("DELETE FROM identities WHERE id=?1", [id])
            .map_err(db)?;
        Ok(before)
    }

    /// Moves the faces, reviews and gallery memberships of `from` into
    /// `into`, unions tags, adds metadata keys `into` lacks, and deletes
    /// `from`. The target's prototype is dropped until the next refresh.
    pub fn merge_identities(&self, into: &str, from: &[String]) -> Result<api::Identity> {
        if from.is_empty() || from.iter().any(|f| f == into) {
            return Err(Error::Invalid(
                "merge needs other identities to merge in".into(),
            ));
        }
        {
            let mut c = self.c();
            let tx = c.transaction().map_err(db)?;
            let target = Self::identity_row(&tx, into)?;
            let mut tags: Vec<String> = target.tags.clone();
            let mut meta = target.metadata.as_object().cloned().unwrap_or_default();
            let now = now_ms();
            for f in from {
                let src = Self::identity_row(&tx, f)?;
                tags.extend(src.tags);
                if let Some(o) = src.metadata.as_object() {
                    for (k, v) in o {
                        meta.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                }
                tx.execute(
                    "UPDATE faces SET identity_id=?1, updated=?3 WHERE identity_id=?2",
                    params![into, f, now],
                )
                .map_err(db)?;
                tx.execute(
                    "UPDATE reviews SET identity_id=?1 WHERE identity_id=?2",
                    params![into, f],
                )
                .map_err(db)?;
                tx.execute(
                    "INSERT OR IGNORE INTO gallery_members(gallery_id, identity_id, added)
                     SELECT gallery_id, ?1, added FROM gallery_members WHERE identity_id=?2",
                    params![into, f],
                )
                .map_err(db)?;
                tx.execute("DELETE FROM identities WHERE id=?1", [f])
                    .map_err(db)?;
            }
            let tags = check_tags(&tags)?;
            let meta = check_metadata(&Value::Object(meta))?;
            tx.execute(
                "UPDATE identities SET tags=?2, metadata=?3, updated=?4 WHERE id=?1",
                params![into, tags, meta, now],
            )
            .map_err(db)?;
            tx.execute("DELETE FROM prototypes WHERE identity_id=?1", [into])
                .map_err(db)?;
            tx.commit().map_err(db)?;
        }
        self.identity(into)
    }

    // ---- sources and faces ----

    /// Stores a source image or frame (deduplicated by content) and returns
    /// its id.
    pub fn put_source(&self, mime: &str, data: &[u8]) -> Result<String> {
        let sha = crate::models::sha256_hex(data);
        let c = self.c();
        if let Some(id) = c
            .query_row("SELECT id FROM sources WHERE sha256=?1", [&sha], |r| {
                r.get::<_, String>(0)
            })
            .optional()
            .map_err(db)?
        {
            return Ok(id);
        }
        let id = new_id("src");
        c.execute(
            "INSERT INTO sources(id, sha256, mime, data, created) VALUES(?1,?2,?3,?4,?5)",
            params![id, sha, mime, data, now_ms()],
        )
        .map_err(db)?;
        Ok(id)
    }

    fn face_from_row(c: &Connection, r: &Row<'_>) -> rusqlite::Result<api::Face> {
        let id: String = r.get(0)?;
        let detection: String = r.get(8)?;
        let det: api::DetectedFace =
            serde_json::from_str(&detection).unwrap_or(api::DetectedFace {
                bbox: api::BBox::default(),
                score: 0.0,
                landmarks: [api::Point::default(); 5],
                pose: None,
            });
        let mut st =
            c.prepare_cached("SELECT model_id FROM embeddings WHERE face_id=?1 ORDER BY model_id")?;
        let models = st
            .query_map([&id], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(api::Face {
            identity_id: r.get(1)?,
            identity_name: r.get(2)?,
            source: api::FaceSource {
                kind: r.get(3)?,
                name: r.get(4)?,
                stored: r.get::<_, Option<String>>(5)?.is_some(),
                frame: r.get::<_, Option<i64>>(6)?.map(|v| v as u64),
                timestamp_ms: r.get::<_, Option<i64>>(7)?.map(|v| v as u64),
            },
            bbox: det.bbox,
            landmarks: det.landmarks,
            det_score: det.score,
            pose: det.pose,
            quality: r.get::<_, f64>(9)? as f32,
            models,
            outlier: r.get::<_, i64>(10)? != 0,
            track: r.get(11)?,
            created: rfc3339(r.get(12)?),
            updated: rfc3339(r.get(13)?),
            id,
        })
    }

    const FACE_COLS: &'static str =
        "f.id, f.identity_id, i.name, f.source_kind, f.source_name, f.source_id, f.frame,
        f.timestamp_ms, f.detection, f.quality, f.outlier, f.track, f.created, f.updated";

    fn face_row(c: &Connection, id: &str) -> Result<api::Face> {
        let sql = format!(
            "SELECT {} FROM faces f LEFT JOIN identities i ON i.id=f.identity_id WHERE f.id=?1",
            Self::FACE_COLS
        );
        c.query_row(&sql, [id], |r| Self::face_from_row(c, r))
            .optional()
            .map_err(db)?
            .ok_or_else(|| Error::NotFound(format!("face {id}")))
    }

    /// A face by id.
    pub fn face(&self, id: &str) -> Result<api::Face> {
        Self::face_row(&self.c(), id)
    }

    /// Stores a face with its crop and embedding.
    pub fn insert_face(&self, f: &NewFace<'_>) -> Result<api::Face> {
        let id = new_id("face");
        {
            let mut c = self.c();
            let tx = c.transaction().map_err(db)?;
            if let Some(iid) = f.identity_id {
                Self::identity_row(&tx, iid)?;
            }
            let now = now_ms();
            let det =
                serde_json::to_string(f.detection).map_err(|e| Error::Invalid(e.to_string()))?;
            tx.execute(
                "INSERT INTO faces(id, identity_id, source_kind, source_name, source_id, frame, timestamp_ms,
                 detection, quality, crop, track, created, updated) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?12)",
                params![
                    id,
                    f.identity_id,
                    f.source_kind,
                    truncate(f.source_name, 1024),
                    f.source_id,
                    f.frame.map(|v| v as i64),
                    f.timestamp_ms.map(|v| v as i64),
                    det,
                    f.quality as f64,
                    f.crop_png,
                    f.track,
                    now
                ],
            )
            .map_err(db)?;
            tx.execute(
                "INSERT INTO embeddings(face_id, model_id, vector) VALUES(?1,?2,?3)",
                params![id, f.model, vec_to_blob(f.embedding)],
            )
            .map_err(db)?;
            if let Some(iid) = f.identity_id {
                tx.execute(
                    "UPDATE identities SET updated=?2 WHERE id=?1",
                    params![iid, now],
                )
                .map_err(db)?;
            }
            tx.commit().map_err(db)?;
        }
        self.face(&id)
    }

    /// Faces, newest first, optionally of one identity or only unassigned.
    pub fn faces(
        &self,
        identity: Option<&str>,
        unassigned: bool,
        limit: Option<u64>,
        offset: Option<u64>,
    ) -> Result<api::Page<api::Face>> {
        let c = self.c();
        let filter = "(?1 IS NULL OR f.identity_id=?1) AND (?2=0 OR f.identity_id IS NULL)";
        let total: i64 = c
            .query_row(
                &format!("SELECT COUNT(*) FROM faces f WHERE {filter}"),
                params![identity, unassigned as i64],
                |r| r.get(0),
            )
            .map_err(db)?;
        let offset = offset.unwrap_or(0);
        let sql = format!(
            "SELECT {} FROM faces f LEFT JOIN identities i ON i.id=f.identity_id WHERE {filter}
             ORDER BY f.created DESC, f.id LIMIT ?3 OFFSET ?4",
            Self::FACE_COLS
        );
        let mut st = c.prepare(&sql).map_err(db)?;
        let items = st
            .query_map(
                params![
                    identity,
                    unassigned as i64,
                    clamp_limit(limit, 100) as i64,
                    offset as i64
                ],
                |r| Self::face_from_row(&c, r),
            )
            .map_err(db)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(db)?;
        Ok(api::Page {
            items,
            total: total as u64,
            offset,
        })
    }

    /// Deletes a face and its embeddings; returns it as it was.
    pub fn delete_face(&self, id: &str) -> Result<api::Face> {
        let c = self.c();
        let before = Self::face_row(&c, id)?;
        if let Some(iid) = &before.identity_id {
            c.execute(
                "UPDATE identities SET updated=?2 WHERE id=?1",
                params![iid, now_ms()],
            )
            .map_err(db)?;
        }
        c.execute("DELETE FROM faces WHERE id=?1", [id])
            .map_err(db)?;
        c.execute(
            "DELETE FROM sources WHERE id NOT IN (SELECT source_id FROM faces WHERE source_id IS NOT NULL)",
            [],
        )
        .map_err(db)?;
        Ok(before)
    }

    /// Links faces to an identity (or unlinks them with `None`).
    pub fn set_face_identity(&self, face_ids: &[String], identity: Option<&str>) -> Result<()> {
        let mut c = self.c();
        let tx = c.transaction().map_err(db)?;
        if let Some(iid) = identity {
            Self::identity_row(&tx, iid)?;
        }
        let now = now_ms();
        for f in face_ids {
            tx.execute(
                "UPDATE identities SET updated=?2 WHERE id=(SELECT identity_id FROM faces WHERE id=?1)",
                params![f, now],
            )
            .map_err(db)?;
            let n = tx
                .execute(
                    "UPDATE faces SET identity_id=?2, outlier=0, updated=?3 WHERE id=?1",
                    params![f, identity, now],
                )
                .map_err(db)?;
            if n == 0 {
                return Err(Error::NotFound(format!("face {f}")));
            }
        }
        if let Some(iid) = identity {
            tx.execute(
                "UPDATE identities SET updated=?2 WHERE id=?1",
                params![iid, now],
            )
            .map_err(db)?;
        }
        tx.commit().map_err(db)
    }

    /// Unlinks one face from an identity; it must be linked to it.
    pub fn detach_face(&self, identity: &str, face: &str) -> Result<()> {
        let f = self.face(face)?;
        if f.identity_id.as_deref() != Some(identity) {
            return Err(Error::NotFound(format!(
                "face {face} on identity {identity}"
            )));
        }
        self.set_face_identity(&[face.to_string()], None)
    }

    /// The aligned crop of a face, PNG.
    pub fn face_crop(&self, id: &str) -> Result<Vec<u8>> {
        self.c()
            .query_row("SELECT crop FROM faces WHERE id=?1", [id], |r| r.get(0))
            .optional()
            .map_err(db)?
            .ok_or_else(|| Error::NotFound(format!("face {id}")))
    }

    /// The stored source image or frame of a face: MIME type and bytes.
    pub fn face_source(&self, id: &str) -> Result<(String, Vec<u8>)> {
        let c = self.c();
        let sid: Option<String> = c
            .query_row("SELECT source_id FROM faces WHERE id=?1", [id], |r| {
                r.get(0)
            })
            .optional()
            .map_err(db)?
            .ok_or_else(|| Error::NotFound(format!("face {id}")))?;
        let sid = sid.ok_or_else(|| Error::NotFound(format!("stored source for face {id}")))?;
        c.query_row("SELECT mime, data FROM sources WHERE id=?1", [&sid], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()
        .map_err(db)?
        .ok_or_else(|| Error::NotFound(format!("stored source for face {id}")))
    }

    /// Ids of faces lacking an embedding for `model`, oldest first.
    pub fn faces_without_embedding(&self, model: &str) -> Result<Vec<String>> {
        let c = self.c();
        let mut st = c
            .prepare(
                "SELECT id FROM faces WHERE id NOT IN (SELECT face_id FROM embeddings WHERE model_id=?1)
                 ORDER BY created, id",
            )
            .map_err(db)?;
        st.query_map(params![model], |r| r.get(0))
            .map_err(db)?
            .collect::<rusqlite::Result<_>>()
            .map_err(db)
    }

    /// Number of faces lacking an embedding for `model`.
    pub fn count_without_embedding(&self, model: &str) -> Result<u64> {
        self.c()
            .query_row(
                "SELECT COUNT(*) FROM faces WHERE id NOT IN (SELECT face_id FROM embeddings WHERE model_id=?1)",
                [model],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n as u64)
            .map_err(db)
    }

    /// Stores (or replaces) a face's embedding for a model.
    pub fn set_embedding(&self, face: &str, model: &str, e: &Embedding) -> Result<()> {
        self.c()
            .execute(
                "INSERT INTO embeddings(face_id, model_id, vector) VALUES(?1,?2,?3)
                 ON CONFLICT(face_id, model_id) DO UPDATE SET vector=?3",
                params![face, model, vec_to_blob(e)],
            )
            .map(|_| ())
            .map_err(db)
    }

    /// A face's embedding for a model.
    pub fn embedding(&self, face: &str, model: &str) -> Result<Option<Embedding>> {
        let b: Option<Vec<u8>> = self
            .c()
            .query_row(
                "SELECT vector FROM embeddings WHERE face_id=?1 AND model_id=?2",
                params![face, model],
                |r| r.get(0),
            )
            .optional()
            .map_err(db)?;
        Ok(b.and_then(|b| blob_to_vec(&b)))
    }

    // ---- search ----

    /// Every identity (in `gallery`, when given) with its non-outlier face
    /// embeddings and prototype for `model`.
    pub fn candidates(
        &self,
        model: &str,
        gallery: Option<&str>,
    ) -> Result<Vec<CandidateSet<IdentityRef>>> {
        let c = self.c();
        let gid = match gallery {
            Some(g) => Some(Self::gallery_id(&c, g)?),
            None => None,
        };
        let mut by_id: BTreeMap<String, CandidateSet<IdentityRef>> = BTreeMap::new();
        let mut st = c
            .prepare(
                "SELECT id, name, external_id FROM identities
                 WHERE ?1 IS NULL OR id IN (SELECT identity_id FROM gallery_members WHERE gallery_id=?1)",
            )
            .map_err(db)?;
        let rows = st
            .query_map(params![gid], |r| {
                Ok(IdentityRef {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    external_id: r.get(2)?,
                })
            })
            .map_err(db)?;
        for r in rows {
            let r = r.map_err(db)?;
            by_id.insert(
                r.id.clone(),
                CandidateSet {
                    key: r,
                    vectors: Vec::new(),
                },
            );
        }
        let mut st = c
            .prepare(
                "SELECT f.identity_id, e.vector FROM faces f JOIN embeddings e ON e.face_id=f.id
                 WHERE e.model_id=?1 AND f.identity_id IS NOT NULL AND f.outlier=0
                 UNION ALL SELECT p.identity_id, p.vector FROM prototypes p JOIN identities i ON i.id=p.identity_id
                 WHERE p.model_id=?1 AND p.updated >= i.updated",
            )
            .map_err(db)?;
        let rows = st
            .query_map([model], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
            })
            .map_err(db)?;
        for r in rows {
            let (iid, blob) = r.map_err(db)?;
            if let (Some(set), Some(v)) = (by_id.get_mut(&iid), blob_to_vec(&blob)) {
                set.vectors.push(v);
            }
        }
        Ok(by_id
            .into_values()
            .filter(|c| !c.vectors.is_empty())
            .collect())
    }

    /// Face embeddings for `model` grouped by identity (in `gallery`, when
    /// given): `identity -> [(face id, embedding)]`.
    pub fn identity_embeddings(
        &self,
        model: &str,
        gallery: Option<&str>,
    ) -> Result<BTreeMap<String, Vec<(String, Embedding)>>> {
        let c = self.c();
        let gid = match gallery {
            Some(g) => Some(Self::gallery_id(&c, g)?),
            None => None,
        };
        let mut st = c
            .prepare(
                "SELECT f.identity_id, f.id, e.vector FROM faces f JOIN embeddings e ON e.face_id=f.id
                 WHERE e.model_id=?1 AND f.identity_id IS NOT NULL
                 AND (?2 IS NULL OR f.identity_id IN (SELECT identity_id FROM gallery_members WHERE gallery_id=?2))
                 ORDER BY f.identity_id, f.created, f.id",
            )
            .map_err(db)?;
        let rows = st
            .query_map(params![model, gid], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                ))
            })
            .map_err(db)?;
        let mut out: BTreeMap<String, Vec<(String, Embedding)>> = BTreeMap::new();
        for r in rows {
            let (iid, fid, blob) = r.map_err(db)?;
            if let Some(v) = blob_to_vec(&blob) {
                out.entry(iid).or_default().push((fid, v));
            }
        }
        Ok(out)
    }

    /// Rejected reviews with the face's embedding for `model`:
    /// `(identity, embedding)`, limited to `gallery` members when given.
    pub fn rejections(
        &self,
        model: &str,
        gallery: Option<&str>,
    ) -> Result<Vec<(String, Embedding)>> {
        let c = self.c();
        let gid = match gallery {
            Some(g) => Some(Self::gallery_id(&c, g)?),
            None => None,
        };
        let mut st = c
            .prepare(
                "SELECT r.identity_id, e.vector FROM reviews r JOIN embeddings e ON e.face_id=r.face_id
                 WHERE r.decision='reject' AND e.model_id=?1
                 AND (?2 IS NULL OR r.identity_id IN (SELECT identity_id FROM gallery_members WHERE gallery_id=?2))",
            )
            .map_err(db)?;
        let rows = st
            .query_map(params![model, gid], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
            })
            .map_err(db)?;
        let mut out = Vec::new();
        for r in rows {
            let (iid, blob) = r.map_err(db)?;
            if let Some(v) = blob_to_vec(&blob) {
                out.push((iid, v));
            }
        }
        Ok(out)
    }

    /// Stores an identity's prototype and marks its outlier faces.
    pub fn set_prototype(
        &self,
        identity: &str,
        model: &str,
        vector: &Embedding,
        faces: usize,
        outliers: &[String],
    ) -> Result<()> {
        let mut c = self.c();
        let tx = c.transaction().map_err(db)?;
        let now = now_ms();
        tx.execute(
            "INSERT INTO prototypes(identity_id, model_id, vector, faces, updated) VALUES(?1,?2,?3,?4,?5)
             ON CONFLICT(identity_id, model_id) DO UPDATE SET vector=?3, faces=?4, updated=?5",
            params![identity, model, vec_to_blob(vector), faces as i64, now],
        )
        .map_err(db)?;
        tx.execute(
            "UPDATE faces SET outlier=0 WHERE identity_id=?1",
            [identity],
        )
        .map_err(db)?;
        for f in outliers {
            tx.execute(
                "UPDATE faces SET outlier=1, updated=?2 WHERE id=?1",
                params![f, now],
            )
            .map_err(db)?;
        }
        tx.commit().map_err(db)
    }

    // ---- galleries ----

    fn gallery_id(c: &Connection, key: &str) -> Result<String> {
        c.query_row(
            "SELECT id FROM galleries WHERE id=?1 OR name=?1",
            [key],
            |r| r.get(0),
        )
        .optional()
        .map_err(db)?
        .ok_or_else(|| Error::NotFound(format!("gallery {key}")))
    }

    fn gallery_id_or_create(c: &Connection, key: &str) -> Result<String> {
        match Self::gallery_id(c, key) {
            Ok(id) => Ok(id),
            Err(Error::NotFound(_)) => {
                validate_gallery_name(key)?;
                let id = new_id("gal");
                let now = now_ms();
                c.execute(
                    "INSERT INTO galleries(id, name, created, updated) VALUES(?1,?2,?3,?3)",
                    params![id, key, now],
                )
                .map_err(db)?;
                Ok(id)
            }
            Err(e) => Err(e),
        }
    }

    fn gallery_row(
        c: &Connection,
        key: &str,
        model: &str,
        default: &Thresholds,
    ) -> Result<api::Gallery> {
        let id = Self::gallery_id(c, key)?;
        let (name, description, thr, thr_model, calibration, created, updated, members): (
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            i64,
            i64,
            i64,
        ) = c
            .query_row(
                "SELECT name, description, thresholds, thresholds_model, calibration, created, updated,
                 (SELECT COUNT(*) FROM gallery_members WHERE gallery_id=galleries.id) FROM galleries WHERE id=?1",
                [&id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)),
            )
            .map_err(db)?;
        let t = Self::pick_thresholds(thr.as_deref(), thr_model.as_deref(), model, default);
        let calibration = if thr_model.as_deref() == Some(model) {
            calibration.and_then(|s| serde_json::from_str(&s).ok())
        } else {
            None
        };
        Ok(api::Gallery {
            id,
            name,
            description,
            members: members as u64,
            thresholds: t.to_api(),
            calibration,
            created: rfc3339(created),
            updated: rfc3339(updated),
        })
    }

    fn pick_thresholds(
        stored: Option<&str>,
        stored_model: Option<&str>,
        model: &str,
        default: &Thresholds,
    ) -> Thresholds {
        match (stored, stored_model) {
            (Some(s), Some(m)) if m == model => serde_json::from_str(s).unwrap_or(*default),
            _ => *default,
        }
    }

    /// A gallery by id or name, with the thresholds that apply to `model`.
    pub fn gallery(&self, key: &str, model: &str, default: &Thresholds) -> Result<api::Gallery> {
        Self::gallery_row(&self.c(), key, model, default)
    }

    /// Every gallery, by name.
    pub fn galleries(&self, model: &str, default: &Thresholds) -> Result<Vec<api::Gallery>> {
        let c = self.c();
        let ids: Vec<String> = {
            let mut st = c
                .prepare("SELECT id FROM galleries ORDER BY name")
                .map_err(db)?;
            st.query_map([], |r| r.get(0))
                .map_err(db)?
                .collect::<rusqlite::Result<_>>()
                .map_err(db)?
        };
        ids.iter()
            .map(|id| Self::gallery_row(&c, id, model, default))
            .collect()
    }

    /// The thresholds for searching `gallery` (or none) with `model`.
    pub fn thresholds(
        &self,
        gallery: Option<&str>,
        model: &str,
        default: &Thresholds,
    ) -> Result<Thresholds> {
        let Some(g) = gallery else {
            return Ok(*default);
        };
        let c = self.c();
        let id = Self::gallery_id(&c, g)?;
        let (thr, thr_model): (Option<String>, Option<String>) = c
            .query_row(
                "SELECT thresholds, thresholds_model FROM galleries WHERE id=?1",
                [&id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(db)?;
        Ok(Self::pick_thresholds(
            thr.as_deref(),
            thr_model.as_deref(),
            model,
            default,
        ))
    }

    /// Creates a gallery.
    pub fn create_gallery(
        &self,
        req: &api::NewGallery,
        model: &str,
        default: &Thresholds,
    ) -> Result<api::Gallery> {
        validate_gallery_name(&req.name)?;
        check_text("description", &req.description, true)?;
        let c = self.c();
        let now = now_ms();
        c.execute(
            "INSERT INTO galleries(id, name, description, created, updated) VALUES(?1,?2,?3,?4,?4)",
            params![new_id("gal"), req.name, req.description, now],
        )
        .map_err(|e| match db(e) {
            Error::Exists(_) => Error::Exists(format!("gallery {}", req.name)),
            other => other,
        })?;
        Self::gallery_row(&c, &req.name, model, default)
    }

    /// Changes a gallery's description or sets its thresholds by hand.
    pub fn update_gallery(
        &self,
        key: &str,
        p: &api::GalleryPatch,
        model: &str,
        default: &Thresholds,
    ) -> Result<api::Gallery> {
        let c = self.c();
        let id = Self::gallery_id(&c, key)?;
        let now = now_ms();
        if let Some(d) = &p.description {
            check_text("description", d, true)?;
            c.execute(
                "UPDATE galleries SET description=?2 WHERE id=?1",
                params![id, d],
            )
            .map_err(db)?;
        }
        if p.threshold.is_some() || p.possible.is_some() {
            let current = Self::gallery_row(&c, &id, model, default)?.thresholds;
            let threshold = p.threshold.unwrap_or(current.threshold);
            let possible = p.possible.unwrap_or(current.possible.min(threshold));
            if !(-1.0..=1.0).contains(&threshold)
                || !(-1.0..=1.0).contains(&possible)
                || possible > threshold
            {
                return Err(Error::Invalid(
                    "thresholds must be in [-1, 1] with possible <= threshold".into(),
                ));
            }
            let mut t = Thresholds::from_threshold(threshold);
            t.possible = possible;
            let s = serde_json::to_string(&t).map_err(|e| Error::Invalid(e.to_string()))?;
            c.execute(
                "UPDATE galleries SET thresholds=?2, thresholds_model=?3, calibration=NULL WHERE id=?1",
                params![id, s, model],
            )
            .map_err(db)?;
        }
        c.execute(
            "UPDATE galleries SET updated=?2 WHERE id=?1",
            params![id, now],
        )
        .map_err(db)?;
        Self::gallery_row(&c, &id, model, default)
    }

    /// Stores a calibration result for a gallery and model.
    pub fn set_calibration(&self, key: &str, model: &str, cal: &Calibration) -> Result<()> {
        let c = self.c();
        let id = Self::gallery_id(&c, key)?;
        let t =
            serde_json::to_string(&cal.thresholds).map_err(|e| Error::Invalid(e.to_string()))?;
        let detail = serde_json::to_string(cal).map_err(|e| Error::Invalid(e.to_string()))?;
        c.execute(
            "UPDATE galleries SET thresholds=?2, thresholds_model=?3, calibration=?4, updated=?5 WHERE id=?1",
            params![id, t, model, detail, now_ms()],
        )
        .map(|_| ())
        .map_err(db)
    }

    /// Deletes a gallery (its identities stay); returns it as it was.
    pub fn delete_gallery(
        &self,
        key: &str,
        model: &str,
        default: &Thresholds,
    ) -> Result<api::Gallery> {
        let c = self.c();
        let before = Self::gallery_row(&c, key, model, default)?;
        c.execute("DELETE FROM galleries WHERE id=?1", [&before.id])
            .map_err(db)?;
        Ok(before)
    }

    /// Adds identities to a gallery.
    pub fn add_members(
        &self,
        key: &str,
        identities: &[String],
        model: &str,
        default: &Thresholds,
    ) -> Result<api::Gallery> {
        let mut c = self.c();
        let tx = c.transaction().map_err(db)?;
        let gid = Self::gallery_id(&tx, key)?;
        let now = now_ms();
        for i in identities {
            Self::identity_row(&tx, i)?;
            tx.execute(
                "INSERT OR IGNORE INTO gallery_members(gallery_id, identity_id, added) VALUES(?1,?2,?3)",
                params![gid, i, now],
            )
            .map_err(db)?;
        }
        tx.execute(
            "UPDATE galleries SET updated=?2 WHERE id=?1",
            params![gid, now],
        )
        .map_err(db)?;
        tx.commit().map_err(db)?;
        Self::gallery_row(&c, &gid, model, default)
    }

    /// Removes an identity from a gallery.
    pub fn remove_member(
        &self,
        key: &str,
        identity: &str,
        model: &str,
        default: &Thresholds,
    ) -> Result<api::Gallery> {
        let c = self.c();
        let gid = Self::gallery_id(&c, key)?;
        let n = c
            .execute(
                "DELETE FROM gallery_members WHERE gallery_id=?1 AND identity_id=?2",
                params![gid, identity],
            )
            .map_err(db)?;
        if n == 0 {
            return Err(Error::NotFound(format!(
                "identity {identity} in gallery {key}"
            )));
        }
        c.execute(
            "UPDATE galleries SET updated=?2 WHERE id=?1",
            params![gid, now_ms()],
        )
        .map_err(db)?;
        Self::gallery_row(&c, &gid, model, default)
    }

    // ---- reviews ----

    /// Records an operator review; a confirmation links the face to the
    /// identity.
    pub fn add_review(
        &self,
        face: &str,
        identity: &str,
        decision: api::ReviewDecision,
        score: Option<f32>,
        operator: &str,
        note: &str,
    ) -> Result<api::Review> {
        check_text("note", note, true)?;
        let id = new_id("rev");
        let now = now_ms();
        {
            let mut c = self.c();
            let tx = c.transaction().map_err(db)?;
            Self::face_row(&tx, face)?;
            Self::identity_row(&tx, identity)?;
            let d = match decision {
                api::ReviewDecision::Confirm => "confirm",
                api::ReviewDecision::Reject => "reject",
            };
            tx.execute(
                "INSERT INTO reviews(id, face_id, identity_id, decision, score, operator, note, created)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                params![id, face, identity, d, score.map(|s| s as f64), operator, note, now],
            )
            .map_err(db)?;
            match decision {
                api::ReviewDecision::Confirm => {
                    tx.execute(
                        "UPDATE faces SET identity_id=?2, outlier=0, updated=?3 WHERE id=?1",
                        params![face, identity, now],
                    )
                    .map_err(db)?;
                }
                api::ReviewDecision::Reject => {
                    tx.execute(
                        "UPDATE faces SET identity_id=NULL, updated=?3 WHERE id=?1 AND identity_id=?2",
                        params![face, identity, now],
                    )
                    .map_err(db)?;
                }
            }
            tx.commit().map_err(db)?;
        }
        Ok(api::Review {
            id,
            face_id: face.to_string(),
            identity_id: identity.to_string(),
            decision,
            score,
            operator: operator.to_string(),
            note: note.to_string(),
            created: rfc3339(now),
        })
    }

    // ---- jobs ----

    fn job_row(c: &Connection, id: &str) -> Result<api::Job> {
        c.query_row(
            "SELECT id, kind, state, progress, message, params, result, error, created, updated,
             (SELECT COUNT(*) FROM job_events WHERE job_id=jobs.id) FROM jobs WHERE id=?1",
            [id],
            |r| {
                let state: String = r.get(2)?;
                Ok(api::Job {
                    id: r.get(0)?,
                    kind: r.get(1)?,
                    state: serde_json::from_value(Value::String(state))
                        .unwrap_or(api::JobState::Failed),
                    progress: r.get::<_, Option<f64>>(3)?.map(|p| p as f32),
                    message: r.get(4)?,
                    params: serde_json::from_str(&r.get::<_, String>(5)?).unwrap_or(Value::Null),
                    result: r
                        .get::<_, Option<String>>(6)?
                        .and_then(|s| serde_json::from_str(&s).ok()),
                    error: r.get(7)?,
                    created: rfc3339(r.get(8)?),
                    updated: rfc3339(r.get(9)?),
                    events: r.get::<_, i64>(10)? as u64,
                })
            },
        )
        .optional()
        .map_err(db)?
        .ok_or_else(|| Error::NotFound(format!("job {id}")))
    }

    /// Creates a queued job.
    pub fn create_job(&self, kind: &str, params: &Value, client: &str) -> Result<api::Job> {
        let c = self.c();
        let id = new_id("job");
        let now = now_ms();
        c.execute(
            "INSERT INTO jobs(id, kind, state, params, client, created, updated) VALUES(?1,?2,'queued',?3,?4,?5,?5)",
            params![id, kind, params.to_string(), client, now],
        )
        .map_err(db)?;
        Self::job_row(&c, &id)
    }

    /// A job by id.
    pub fn job(&self, id: &str) -> Result<api::Job> {
        Self::job_row(&self.c(), id)
    }

    /// Jobs, newest first.
    pub fn jobs(&self, limit: Option<u64>) -> Result<Vec<api::Job>> {
        let c = self.c();
        let ids: Vec<String> = {
            let mut st = c
                .prepare("SELECT id FROM jobs ORDER BY created DESC, id LIMIT ?1")
                .map_err(db)?;
            st.query_map([clamp_limit(limit, 50) as i64], |r| r.get(0))
                .map_err(db)?
                .collect::<rusqlite::Result<_>>()
                .map_err(db)?
        };
        ids.iter().map(|id| Self::job_row(&c, id)).collect()
    }

    /// Updates a job's state, progress, message, result or error. A job in
    /// a final state is not changed.
    pub fn update_job(
        &self,
        id: &str,
        state: Option<api::JobState>,
        progress: Option<f32>,
        message: Option<&str>,
        result: Option<&Value>,
        error: Option<&str>,
    ) -> Result<()> {
        let c = self.c();
        let state = state.map(|s| {
            serde_json::to_value(s)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
        });
        c.execute(
            "UPDATE jobs SET state=COALESCE(?2, state), progress=COALESCE(?3, progress), message=COALESCE(?4, message),
             result=COALESCE(?5, result), error=COALESCE(?6, error), updated=?7
             WHERE id=?1 AND state NOT IN ('succeeded','failed','cancelled')",
            params![
                id,
                state.flatten(),
                progress.map(|p| p as f64),
                message,
                result.map(|r| r.to_string()),
                error,
                now_ms()
            ],
        )
        .map(|_| ())
        .map_err(db)
    }

    /// Appends an event to a job and returns its sequence number.
    pub fn add_job_event(&self, id: &str, event: &Value) -> Result<u64> {
        let c = self.c();
        let seq: i64 = c
            .query_row(
                "SELECT COALESCE(MAX(seq), 0) + 1 FROM job_events WHERE job_id=?1",
                [id],
                |r| r.get(0),
            )
            .map_err(db)?;
        c.execute(
            "INSERT INTO job_events(job_id, seq, event) VALUES(?1,?2,?3)",
            params![id, seq, event.to_string()],
        )
        .map_err(db)?;
        Ok(seq as u64)
    }

    /// A job's events after `after`, at most `limit`.
    pub fn job_events(&self, id: &str, after: u64, limit: u64) -> Result<Vec<api::JobEvent>> {
        let c = self.c();
        Self::job_row(&c, id)?;
        let mut st = c
            .prepare("SELECT seq, event FROM job_events WHERE job_id=?1 AND seq>?2 ORDER BY seq LIMIT ?3")
            .map_err(db)?;
        st.query_map(
            params![id, after as i64, limit.clamp(1, 10_000) as i64],
            |r| {
                Ok(api::JobEvent {
                    seq: r.get::<_, i64>(0)? as u64,
                    event: serde_json::from_str(&r.get::<_, String>(1)?).unwrap_or(Value::Null),
                })
            },
        )
        .map_err(db)?
        .collect::<rusqlite::Result<_>>()
        .map_err(db)
    }

    /// Marks jobs left queued or running by a previous run as failed.
    pub fn fail_interrupted_jobs(&self) -> Result<u64> {
        self.c()
            .execute(
                "UPDATE jobs SET state='failed', error='interrupted by a daemon restart', updated=?1
                 WHERE state IN ('queued','running')",
                [now_ms()],
            )
            .map(|n| n as u64)
            .map_err(db)
    }

    // ---- audit ----

    /// Appends an audit record and returns its sequence number.
    pub fn audit(&self, a: &AuditRecord) -> Result<u64> {
        let c = self.c();
        c.execute(
            "INSERT INTO audit(time, client, operator, uid, pid, action, target, source, detail)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                now_ms(),
                truncate(&a.client, 128),
                truncate(&a.operator, 128),
                a.uid,
                a.pid,
                a.action,
                a.target,
                truncate(&a.source, 1024),
                a.detail.to_string()
            ],
        )
        .map_err(db)?;
        Ok(c.last_insert_rowid() as u64)
    }

    /// Audit entries after `after`, oldest first, filtered by action
    /// (prefix match, so `identity.` gives every identity change) and
    /// target.
    pub fn audit_log(
        &self,
        after: Option<u64>,
        action: Option<&str>,
        target: Option<&str>,
        limit: Option<u64>,
    ) -> Result<Vec<api::AuditEntry>> {
        let c = self.c();
        let prefix = action.map(|a| format!("{}%", a.replace('%', "")));
        let mut st = c
            .prepare(
                "SELECT seq, time, client, operator, uid, pid, action, target, source, detail FROM audit
                 WHERE seq>?1 AND (?2 IS NULL OR action LIKE ?2) AND (?3 IS NULL OR target=?3)
                 ORDER BY seq LIMIT ?4",
            )
            .map_err(db)?;
        st.query_map(
            params![
                after.unwrap_or(0) as i64,
                prefix,
                target,
                clamp_limit(limit, 100) as i64
            ],
            |r| {
                Ok(api::AuditEntry {
                    seq: r.get::<_, i64>(0)? as u64,
                    time: rfc3339(r.get(1)?),
                    client: r.get(2)?,
                    operator: r.get(3)?,
                    uid: r.get(4)?,
                    pid: r.get(5)?,
                    action: r.get(6)?,
                    target: r.get(7)?,
                    source: r.get(8)?,
                    detail: serde_json::from_str(&r.get::<_, String>(9)?).unwrap_or(Value::Null),
                })
            },
        )
        .map_err(db)?
        .collect::<rusqlite::Result<_>>()
        .map_err(db)
    }

    /// Record counts.
    pub fn counts(&self) -> Result<api::Counts> {
        let c = self.c();
        let n = |sql: &str| {
            c.query_row(sql, [], |r| r.get::<_, i64>(0))
                .map(|v| v as u64)
                .map_err(db)
        };
        Ok(api::Counts {
            identities: n("SELECT COUNT(*) FROM identities")?,
            faces: n("SELECT COUNT(*) FROM faces")?,
            unassigned_faces: n("SELECT COUNT(*) FROM faces WHERE identity_id IS NULL")?,
            galleries: n("SELECT COUNT(*) FROM galleries")?,
            active_jobs: n("SELECT COUNT(*) FROM jobs WHERE state IN ('queued','running')")?,
        })
    }
}

fn truncate(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Genuine and impostor scores for calibration: every pair of faces of the
/// same identity is genuine; pairs across identities and rejected reviews
/// are impostors. At most `max_pairs` of each, taken evenly.
pub fn labelled_scores(
    by_identity: &BTreeMap<String, Vec<(String, Embedding)>>,
    rejections: &[(String, Embedding)],
    max_pairs: usize,
) -> (Vec<f32>, Vec<f32>) {
    let mut genuine = Vec::new();
    let mut impostor = Vec::new();
    let all: Vec<(&String, &Embedding)> = by_identity
        .iter()
        .flat_map(|(iid, faces)| faces.iter().map(move |(_, e)| (iid, e)))
        .collect();
    let n = all.len();
    let total_pairs = n.saturating_mul(n.saturating_sub(1)) / 2;
    let step = (total_pairs / max_pairs.max(1) / 2).max(1);
    let mut k = 0usize;
    for i in 0..n {
        for j in i + 1..n {
            let same = all[i].0 == all[j].0;
            if same {
                if genuine.len() < max_pairs {
                    genuine.push(all[i].1.cosine(all[j].1));
                }
            } else {
                k += 1;
                if k % step == 0 && impostor.len() < max_pairs {
                    impostor.push(all[i].1.cosine(all[j].1));
                }
            }
        }
    }
    let index: HashMap<&String, &Vec<(String, Embedding)>> = by_identity.iter().collect();
    for (iid, e) in rejections {
        if let Some(faces) = index.get(iid)
            && let Some(best) = faces.iter().map(|(_, f)| f.cosine(e)).reduce(f32::max)
        {
            impostor.push(best);
        }
    }
    (genuine, impostor)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn det() -> api::DetectedFace {
        api::DetectedFace {
            bbox: api::BBox {
                x: 1.0,
                y: 2.0,
                width: 30.0,
                height: 40.0,
            },
            score: 0.9,
            landmarks: [api::Point { x: 1.0, y: 1.0 }; 5],
            pose: Some(api::HeadPose {
                yaw: 12.0,
                pitch: 0.0,
                roll: 0.0,
            }),
        }
    }

    fn emb(v: &[f32]) -> Embedding {
        Embedding::new(v.to_vec()).unwrap()
    }

    fn add_face(s: &Store, identity: Option<&str>, v: &[f32]) -> api::Face {
        let d = det();
        let e = emb(v);
        s.insert_face(&NewFace {
            identity_id: identity,
            source_kind: "image",
            source_name: "a.jpg",
            source_id: None,
            frame: None,
            timestamp_ms: None,
            detection: &d,
            quality: 0.8,
            crop_png: b"png",
            track: None,
            model: "m1",
            embedding: &e,
        })
        .unwrap()
    }

    fn defaults() -> Thresholds {
        Thresholds::from_threshold(0.5)
    }

    #[test]
    fn identity_crud_and_search() {
        let s = Store::open_in_memory().unwrap();
        let a = s
            .create_identity(&api::NewIdentity {
                name: "Ada Lovelace".into(),
                external_id: Some("E1".into()),
                metadata: json!({"dept": "math"}),
                tags: vec!["staff".into(), "staff".into()],
                galleries: vec!["watch".into()],
            })
            .unwrap();
        assert_eq!(a.tags, vec!["staff"]);
        assert_eq!(a.galleries, vec!["watch"]);
        let dup = s.create_identity(&api::NewIdentity {
            name: "X".into(),
            external_id: Some("E1".into()),
            metadata: json!({}),
            ..Default::default()
        });
        assert!(matches!(dup, Err(Error::Exists(_))));
        assert!(
            s.create_identity(&api::NewIdentity {
                name: " ".into(),
                metadata: json!({}),
                ..Default::default()
            })
            .is_err()
        );
        s.create_identity(&api::NewIdentity {
            name: "Bob".into(),
            metadata: json!({}),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(
            s.identities(Some("ada"), None, None, None).unwrap().total,
            1
        );
        assert_eq!(
            s.identities(Some("100%"), None, None, None).unwrap().total,
            0
        );
        assert_eq!(
            s.identities(None, Some("watch"), None, None).unwrap().total,
            1
        );
        assert_eq!(
            s.identities(None, None, Some(1), None).unwrap().items.len(),
            1
        );
        let up = s
            .update_identity(
                &a.id,
                &api::IdentityPatch {
                    name: Some("Ada King".into()),
                    external_id: Some(String::new()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!((up.name.as_str(), up.external_id), ("Ada King", None));
        assert!(
            s.update_identity("idn_missing", &api::IdentityPatch::default())
                .is_err()
        );
        let gone = s.delete_identity(&a.id).unwrap();
        assert_eq!(gone.id, a.id);
        assert!(matches!(s.identity(&a.id), Err(Error::NotFound(_))));
    }

    #[test]
    fn faces_link_unlink_and_merge() {
        let s = Store::open_in_memory().unwrap();
        let new = |n: &str| {
            s.create_identity(&api::NewIdentity {
                name: n.into(),
                metadata: json!({"k": n}),
                tags: vec![n.into()],
                ..Default::default()
            })
            .unwrap()
        };
        let a = new("a");
        let b = new("b");
        let f1 = add_face(&s, Some(&a.id), &[1.0, 0.0]);
        let f2 = add_face(&s, None, &[0.0, 1.0]);
        let f3 = add_face(&s, Some(&b.id), &[1.0, 1.0]);
        assert_eq!(f1.identity_name.as_deref(), Some("a"));
        assert_eq!(f1.models, vec!["m1"]);
        assert_eq!(f1.pose.unwrap().yaw, 12.0);
        assert_eq!(s.faces(None, true, None, None).unwrap().total, 1);
        s.set_face_identity(std::slice::from_ref(&f2.id), Some(&a.id))
            .unwrap();
        assert_eq!(s.identity(&a.id).unwrap().faces, 2);
        assert!(s.detach_face(&b.id, &f2.id).is_err());
        s.detach_face(&a.id, &f2.id).unwrap();
        assert!(s.set_face_identity(&["face_nope".into()], None).is_err());
        let m = s
            .merge_identities(&a.id, std::slice::from_ref(&b.id))
            .unwrap();
        assert_eq!(m.faces, 2);
        assert_eq!(m.tags, vec!["a", "b"]);
        assert_eq!(m.metadata, json!({"k": "a"}));
        assert!(s.identity(&b.id).is_err());
        assert_eq!(
            s.face(&f3.id).unwrap().identity_id.as_deref(),
            Some(a.id.as_str())
        );
        assert!(s.merge_identities(&a.id, &[]).is_err());
        assert_eq!(s.face_crop(&f1.id).unwrap(), b"png");
        assert!(s.face_source(&f1.id).is_err());
        s.delete_face(&f1.id).unwrap();
        assert!(s.face(&f1.id).is_err());
    }

    #[test]
    fn sources_are_deduplicated_and_served() {
        let s = Store::open_in_memory().unwrap();
        let id1 = s.put_source("image/jpeg", b"jpegdata").unwrap();
        let id2 = s.put_source("image/jpeg", b"jpegdata").unwrap();
        assert_eq!(id1, id2);
        let d = det();
        let e = emb(&[1.0]);
        let f = s
            .insert_face(&NewFace {
                identity_id: None,
                source_kind: "video",
                source_name: "cam.mp4",
                source_id: Some(&id1),
                frame: Some(4),
                timestamp_ms: Some(2000),
                detection: &d,
                quality: 0.5,
                crop_png: b"c",
                track: Some("job_x/1"),
                model: "m1",
                embedding: &e,
            })
            .unwrap();
        assert!(f.source.stored);
        assert_eq!(f.source.timestamp_ms, Some(2000));
        assert_eq!(
            s.face_source(&f.id).unwrap(),
            ("image/jpeg".to_string(), b"jpegdata".to_vec())
        );
    }

    #[test]
    fn candidates_respect_gallery_model_and_outliers() {
        let s = Store::open_in_memory().unwrap();
        let a = s
            .create_identity(&api::NewIdentity {
                name: "a".into(),
                metadata: json!({}),
                galleries: vec!["g".into()],
                ..Default::default()
            })
            .unwrap();
        let b = s
            .create_identity(&api::NewIdentity {
                name: "b".into(),
                metadata: json!({}),
                ..Default::default()
            })
            .unwrap();
        let fa = add_face(&s, Some(&a.id), &[1.0, 0.0]);
        add_face(&s, Some(&b.id), &[0.0, 1.0]);
        assert_eq!(s.candidates("m1", None).unwrap().len(), 2);
        let g = s.candidates("m1", Some("g")).unwrap();
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].key.name, "a");
        assert!(s.candidates("m2", None).unwrap().is_empty());
        assert!(s.candidates("m1", Some("nope")).is_err());
        s.set_prototype(
            &a.id,
            "m1",
            &emb(&[1.0, 0.1]),
            1,
            std::slice::from_ref(&fa.id),
        )
        .unwrap();
        let g = s.candidates("m1", Some("g")).unwrap();
        assert_eq!(g[0].vectors.len(), 1);
        assert!(s.face(&fa.id).unwrap().outlier);
        assert_eq!(s.count_without_embedding("m2").unwrap(), 2);
        s.set_embedding(&fa.id, "m2", &emb(&[1.0])).unwrap();
        assert_eq!(s.faces_without_embedding("m2").unwrap().len(), 1);
        assert!(s.embedding(&fa.id, "m2").unwrap().is_some());
    }

    #[test]
    fn galleries_thresholds_and_members() {
        let s = Store::open_in_memory().unwrap();
        let d = defaults();
        let g = s
            .create_gallery(
                &api::NewGallery {
                    name: "watch".into(),
                    description: "front door".into(),
                },
                "m1",
                &d,
            )
            .unwrap();
        assert!(!g.thresholds.calibrated);
        assert!(
            s.create_gallery(
                &api::NewGallery {
                    name: "watch".into(),
                    ..Default::default()
                },
                "m1",
                &d
            )
            .is_err()
        );
        assert!(
            s.create_gallery(
                &api::NewGallery {
                    name: "a/b".into(),
                    ..Default::default()
                },
                "m1",
                &d
            )
            .is_err()
        );
        let i = s
            .create_identity(&api::NewIdentity {
                name: "x".into(),
                metadata: json!({}),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            s.add_members("watch", std::slice::from_ref(&i.id), "m1", &d)
                .unwrap()
                .members,
            1
        );
        assert!(
            s.add_members("watch", &["idn_nope".into()], "m1", &d)
                .is_err()
        );
        let p = api::GalleryPatch {
            threshold: Some(0.6),
            ..Default::default()
        };
        let up = s.update_gallery(&g.id, &p, "m1", &d).unwrap();
        assert_eq!(up.thresholds.threshold, 0.6);
        // Thresholds set for one model don't apply to another.
        assert_eq!(
            s.thresholds(Some("watch"), "m2", &d).unwrap().threshold,
            0.5
        );
        let bad = api::GalleryPatch {
            threshold: Some(0.2),
            possible: Some(0.3),
            ..Default::default()
        };
        assert!(s.update_gallery("watch", &bad, "m1", &d).is_err());
        assert_eq!(
            s.remove_member("watch", &i.id, "m1", &d).unwrap().members,
            0
        );
        assert!(s.remove_member("watch", &i.id, "m1", &d).is_err());
        assert_eq!(s.galleries("m1", &d).unwrap().len(), 1);
        s.delete_gallery("watch", "m1", &d).unwrap();
        assert!(s.gallery("watch", "m1", &d).is_err());
        assert!(s.identity(&i.id).is_ok());
    }

    #[test]
    fn reviews_link_and_unlink() {
        let s = Store::open_in_memory().unwrap();
        let i = s
            .create_identity(&api::NewIdentity {
                name: "x".into(),
                metadata: json!({}),
                ..Default::default()
            })
            .unwrap();
        let f = add_face(&s, None, &[1.0, 0.0]);
        let r = s
            .add_review(
                &f.id,
                &i.id,
                api::ReviewDecision::Confirm,
                Some(0.7),
                "op",
                "looks right",
            )
            .unwrap();
        assert_eq!(r.operator, "op");
        assert_eq!(
            s.face(&f.id).unwrap().identity_id.as_deref(),
            Some(i.id.as_str())
        );
        s.add_review(&f.id, &i.id, api::ReviewDecision::Reject, None, "op2", "")
            .unwrap();
        assert!(s.face(&f.id).unwrap().identity_id.is_none());
        assert_eq!(s.rejections("m1", None).unwrap().len(), 1);
        assert!(
            s.add_review(
                "face_nope",
                &i.id,
                api::ReviewDecision::Confirm,
                None,
                "",
                ""
            )
            .is_err()
        );
    }

    #[test]
    fn jobs_and_events() {
        let s = Store::open_in_memory().unwrap();
        let j = s
            .create_job("calibrate", &json!({"gallery": "g"}), "cli")
            .unwrap();
        assert_eq!(j.state, api::JobState::Queued);
        s.update_job(
            &j.id,
            Some(api::JobState::Running),
            Some(0.5),
            Some("half"),
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            s.add_job_event(&j.id, &json!({"type": "progress"}))
                .unwrap(),
            1
        );
        assert_eq!(s.add_job_event(&j.id, &json!({"type": "done"})).unwrap(), 2);
        assert_eq!(s.job_events(&j.id, 1, 100).unwrap().len(), 1);
        s.update_job(
            &j.id,
            Some(api::JobState::Succeeded),
            Some(1.0),
            None,
            Some(&json!({"ok": true})),
            None,
        )
        .unwrap();
        s.update_job(
            &j.id,
            Some(api::JobState::Failed),
            None,
            None,
            None,
            Some("late"),
        )
        .unwrap();
        let j = s.job(&j.id).unwrap();
        assert_eq!(j.state, api::JobState::Succeeded);
        assert_eq!(j.events, 2);
        assert_eq!(j.result, Some(json!({"ok": true})));
        let k = s.create_job("reembed", &json!({}), "cli").unwrap();
        assert_eq!(s.fail_interrupted_jobs().unwrap(), 1);
        assert_eq!(s.job(&k.id).unwrap().state, api::JobState::Failed);
        assert_eq!(s.jobs(None).unwrap().len(), 2);
        assert!(s.job_events("job_nope", 0, 10).is_err());
    }

    #[test]
    fn audit_log_filters() {
        let s = Store::open_in_memory().unwrap();
        for (action, target) in [
            ("recognize", ""),
            ("identity.create", "idn_1"),
            ("identity.update", "idn_1"),
        ] {
            s.audit(&AuditRecord {
                client: "cli".into(),
                uid: Some(1000),
                action: action.into(),
                target: target.into(),
                detail: json!({"n": 1}),
                ..Default::default()
            })
            .unwrap();
        }
        assert_eq!(s.audit_log(None, None, None, None).unwrap().len(), 3);
        assert_eq!(
            s.audit_log(None, Some("identity."), None, None)
                .unwrap()
                .len(),
            2
        );
        assert_eq!(s.audit_log(Some(2), None, None, None).unwrap().len(), 1);
        let e = &s.audit_log(None, None, Some("idn_1"), Some(1)).unwrap()[0];
        assert_eq!((e.action.as_str(), e.uid), ("identity.create", Some(1000)));
    }

    #[test]
    fn models_registry() {
        let s = Store::open_in_memory().unwrap();
        let seed = |id: &str, role: &str| ModelSeed {
            id: id.into(),
            role: role.into(),
            name: id.into(),
            version: "1".into(),
            license: "MIT".into(),
            source: String::new(),
            url: String::new(),
            sha256: String::new(),
            file: format!("{id}.onnx"),
        };
        s.seed_models(&[
            seed("det", "detector"),
            seed("rec1", "recognizer"),
            seed("rec2", "recognizer"),
        ])
        .unwrap();
        assert_eq!(
            s.active_model("recognizer").unwrap().as_deref(),
            Some("rec1")
        );
        assert_eq!(s.activate_model("rec2").unwrap(), "recognizer");
        s.seed_models(&[seed("rec1", "recognizer")]).unwrap();
        assert_eq!(
            s.active_model("recognizer").unwrap().as_deref(),
            Some("rec2")
        );
        let ms = s.models(&|f| f == "det.onnx").unwrap();
        assert_eq!(ms.iter().filter(|m| m.present).count(), 1);
        assert!(s.activate_model("nope").is_err());
        let c = s.counts().unwrap();
        assert_eq!(c.identities, 0);
    }

    #[test]
    fn reopening_keeps_data_and_checks_version() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("store.db");
        {
            let s = Store::open(&p).unwrap();
            s.create_identity(&api::NewIdentity {
                name: "kept".into(),
                metadata: json!({}),
                ..Default::default()
            })
            .unwrap();
        }
        let s = Store::open(&p).unwrap();
        assert_eq!(s.identities(None, None, None, None).unwrap().total, 1);
        s.c()
            .execute("UPDATE meta SET value='99' WHERE key='schema_version'", [])
            .unwrap();
        drop(s);
        assert!(matches!(Store::open(&p), Err(Error::Format(_))));
    }

    #[test]
    fn labelled_scores_pairs() {
        let mut m = BTreeMap::new();
        m.insert(
            "a".to_string(),
            vec![
                ("1".into(), emb(&[1.0, 0.0])),
                ("2".into(), emb(&[1.0, 0.1])),
            ],
        );
        m.insert("b".to_string(), vec![("3".into(), emb(&[0.0, 1.0]))]);
        let (g, i) = labelled_scores(&m, &[("a".into(), emb(&[0.5, 0.5]))], 100);
        assert_eq!(g.len(), 1);
        assert_eq!(i.len(), 3);
        assert!(g[0] > 0.9);
    }
}
