use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::crypto::{KdfParams, NONCE_LEN, SALT_LEN};
use crate::error::{Result, VaultError};

pub const SCHEMA_VERSION: i64 = 2;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultMeta {
    pub kdf_m: u32,
    pub kdf_t: u32,
    pub kdf_p: u32,
    pub salt: Vec<u8>,
    pub verifier: Vec<u8>,
    pub created_at: String,
    pub updated_at: String,
}

impl VaultMeta {
    pub fn kdf_params(&self) -> KdfParams {
        KdfParams {
            m_cost: self.kdf_m,
            t_cost: self.kdf_t,
            p_cost: self.kdf_p,
        }
    }
}

pub struct Store {
    conn: Connection,
}

/// A generic encrypted document inside a named collection.
///
/// Used by the "物品库" (materials / products / categories / stats) and any
/// future non-credential records: the whole document is encrypted as one JSON
/// blob, so the schema can evolve without touching SQLite.
#[derive(Debug, Clone)]
pub struct StoredRecordRow {
    pub collection: String,
    pub id: String,
    pub ciphertext: Vec<u8>,
    pub nonce: Vec<u8>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct StoredEntryRow {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub tags_json: String,
    pub folder_id: Option<String>,
    pub hints_json: String,
    pub ciphertext: Vec<u8>,
    pub nonce: Vec<u8>,
    pub created_at: String,
    pub updated_at: String,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| VaultError::Storage(format!("create dir: {e}")))?;
            }
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let store = Self { conn };
        store.init_schema()?;
        Ok(store)
    }

    pub fn open_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let store = Self { conn };
        store.init_schema()?;
        Ok(store)
    }

    fn init_schema(&self) -> Result<()> {
        self.conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS vault_meta (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                schema_version INTEGER NOT NULL,
                kdf_m INTEGER NOT NULL,
                kdf_t INTEGER NOT NULL,
                kdf_p INTEGER NOT NULL,
                salt BLOB NOT NULL,
                verifier BLOB NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS entries (
                id TEXT PRIMARY KEY,
                kind TEXT NOT NULL,
                title TEXT NOT NULL,
                tags_json TEXT NOT NULL DEFAULT '[]',
                folder_id TEXT,
                hints_json TEXT NOT NULL DEFAULT '[]',
                ciphertext BLOB NOT NULL,
                nonce BLOB NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_entries_title ON entries(title);
            CREATE INDEX IF NOT EXISTS idx_entries_kind ON entries(kind);

            -- Generic encrypted documents (物品库 etc). One JSON blob per row,
            -- keyed by (collection, id); the blob itself carries the fields.
            CREATE TABLE IF NOT EXISTS records (
                collection TEXT NOT NULL,
                id TEXT NOT NULL,
                ciphertext BLOB NOT NULL,
                nonce BLOB NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                PRIMARY KEY (collection, id)
            );

            CREATE INDEX IF NOT EXISTS idx_records_collection ON records(collection);
            "#,
        )?;
        Ok(())
    }

    pub fn has_vault(&self) -> Result<bool> {
        let n: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM vault_meta", [], |r| r.get(0))?;
        Ok(n > 0)
    }

    pub fn write_meta(
        &self,
        kdf: &KdfParams,
        salt: &[u8],
        verifier: &[u8],
        now: &str,
    ) -> Result<()> {
        if salt.len() != SALT_LEN {
            return Err(VaultError::InvalidData("invalid salt length".into()));
        }
        self.conn.execute(
            r#"
            INSERT INTO vault_meta (id, schema_version, kdf_m, kdf_t, kdf_p, salt, verifier, created_at, updated_at)
            VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)
            ON CONFLICT(id) DO UPDATE SET
                schema_version=excluded.schema_version,
                kdf_m=excluded.kdf_m,
                kdf_t=excluded.kdf_t,
                kdf_p=excluded.kdf_p,
                salt=excluded.salt,
                verifier=excluded.verifier,
                updated_at=excluded.updated_at
            "#,
            params![
                SCHEMA_VERSION,
                kdf.m_cost,
                kdf.t_cost,
                kdf.p_cost,
                salt,
                verifier,
                now
            ],
        )?;
        Ok(())
    }

    pub fn load_meta(&self) -> Result<Option<VaultMeta>> {
        let row = self
            .conn
            .query_row(
                "SELECT kdf_m, kdf_t, kdf_p, salt, verifier, created_at, updated_at FROM vault_meta WHERE id = 1",
                [],
                |r| {
                    Ok(VaultMeta {
                        kdf_m: r.get(0)?,
                        kdf_t: r.get(1)?,
                        kdf_p: r.get(2)?,
                        salt: r.get(3)?,
                        verifier: r.get(4)?,
                        created_at: r.get(5)?,
                        updated_at: r.get(6)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn upsert_entry(&self, row: &StoredEntryRow) -> Result<()> {
        if row.nonce.len() != NONCE_LEN {
            return Err(VaultError::InvalidData("invalid nonce length".into()));
        }
        self.conn.execute(
            r#"
            INSERT INTO entries (id, kind, title, tags_json, folder_id, hints_json, ciphertext, nonce, created_at, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            ON CONFLICT(id) DO UPDATE SET
                kind=excluded.kind,
                title=excluded.title,
                tags_json=excluded.tags_json,
                folder_id=excluded.folder_id,
                hints_json=excluded.hints_json,
                ciphertext=excluded.ciphertext,
                nonce=excluded.nonce,
                updated_at=excluded.updated_at
            "#,
            params![
                row.id,
                row.kind,
                row.title,
                row.tags_json,
                row.folder_id,
                row.hints_json,
                row.ciphertext,
                row.nonce,
                row.created_at,
                row.updated_at
            ],
        )?;
        Ok(())
    }

    pub fn get_entry(&self, id: &str) -> Result<Option<StoredEntryRow>> {
        let row = self
            .conn
            .query_row(
                r#"
                SELECT id, kind, title, tags_json, folder_id, hints_json, ciphertext, nonce, created_at, updated_at
                FROM entries WHERE id = ?1
                "#,
                params![id],
                row_to_stored,
            )
            .optional()?;
        Ok(row)
    }

    pub fn list_entries(&self) -> Result<Vec<StoredEntryRow>> {
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, kind, title, tags_json, folder_id, hints_json, ciphertext, nonce, created_at, updated_at
            FROM entries ORDER BY updated_at DESC, title ASC
            "#,
        )?;
        let rows = stmt.query_map([], row_to_stored)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn delete_entry(&self, id: &str) -> Result<bool> {
        let n = self
            .conn
            .execute("DELETE FROM entries WHERE id = ?1", params![id])?;
        Ok(n > 0)
    }

    pub fn find_by_hint(&self, hint: &str) -> Result<Vec<StoredEntryRow>> {
        let needle = format!("%{hint}%");
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, kind, title, tags_json, folder_id, hints_json, ciphertext, nonce, created_at, updated_at
            FROM entries
            WHERE hints_json LIKE ?1 OR title LIKE ?1
            ORDER BY updated_at DESC
            "#,
        )?;
        let rows = stmt.query_map(params![needle], row_to_stored)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    // ---- generic encrypted documents -------------------------------------

    pub fn upsert_record(&self, row: &StoredRecordRow) -> Result<()> {
        if row.nonce.len() != NONCE_LEN {
            return Err(VaultError::InvalidData("invalid nonce length".into()));
        }
        self.conn.execute(
            r#"
            INSERT INTO records (collection, id, ciphertext, nonce, created_at, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(collection, id) DO UPDATE SET
                ciphertext=excluded.ciphertext,
                nonce=excluded.nonce,
                updated_at=excluded.updated_at
            "#,
            params![
                row.collection,
                row.id,
                row.ciphertext,
                row.nonce,
                row.created_at,
                row.updated_at
            ],
        )?;
        Ok(())
    }

    pub fn list_records(&self, collection: &str) -> Result<Vec<StoredRecordRow>> {
        let mut stmt = self.conn.prepare(
            r#"
            SELECT collection, id, ciphertext, nonce, created_at, updated_at
            FROM records WHERE collection = ?1
            ORDER BY updated_at DESC
            "#,
        )?;
        let rows = stmt.query_map(params![collection], row_to_record)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn get_record(&self, collection: &str, id: &str) -> Result<Option<StoredRecordRow>> {
        let row = self
            .conn
            .query_row(
                r#"
                SELECT collection, id, ciphertext, nonce, created_at, updated_at
                FROM records WHERE collection = ?1 AND id = ?2
                "#,
                params![collection, id],
                row_to_record,
            )
            .optional()?;
        Ok(row)
    }

    pub fn delete_record(&self, collection: &str, id: &str) -> Result<bool> {
        let n = self.conn.execute(
            "DELETE FROM records WHERE collection = ?1 AND id = ?2",
            params![collection, id],
        )?;
        Ok(n > 0)
    }

    pub fn clear_records(&self, collection: &str) -> Result<usize> {
        let n = self
            .conn
            .execute("DELETE FROM records WHERE collection = ?1", params![collection])?;
        Ok(n)
    }
}

fn row_to_record(r: &rusqlite::Row<'_>) -> rusqlite::Result<StoredRecordRow> {
    Ok(StoredRecordRow {
        collection: r.get(0)?,
        id: r.get(1)?,
        ciphertext: r.get(2)?,
        nonce: r.get(3)?,
        created_at: r.get(4)?,
        updated_at: r.get(5)?,
    })
}

fn row_to_stored(r: &rusqlite::Row<'_>) -> rusqlite::Result<StoredEntryRow> {
    Ok(StoredEntryRow {
        id: r.get(0)?,
        kind: r.get(1)?,
        title: r.get(2)?,
        tags_json: r.get(3)?,
        folder_id: r.get(4)?,
        hints_json: r.get(5)?,
        ciphertext: r.get(6)?,
        nonce: r.get(7)?,
        created_at: r.get(8)?,
        updated_at: r.get(9)?,
    })
}
