use std::path::{Path, PathBuf};

use chrono::Utc;
use uuid::Uuid;

use crate::crypto::{Crypto, KdfParams, MasterSecrets};
use crate::error::{Result, VaultError};
use crate::models::{Entry, EntryKind, EntryMeta, EntrySecrets, NewEntry};
use crate::store::{Store, StoredEntryRow, VaultMeta};

pub struct Vault {
    path: PathBuf,
    store: Store,
    secrets: Option<MasterSecrets>,
    meta: Option<VaultMeta>,
}

impl Vault {
    pub fn create(path: impl AsRef<Path>, master_password: &str) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        if path.exists() && path.metadata().map(|m| m.len() > 0).unwrap_or(false) {
            // Allow empty placeholder files; reject non-empty existing vaults.
            if Store::open(&path)?.has_vault()? {
                return Err(VaultError::AlreadyExists(path.display().to_string()));
            }
        }
        crate::password_policy::validate_master_password(master_password)?;
        let store = Store::open(&path)?;
        Self::create_with_store(path, store, master_password, &KdfParams::default())
    }

    pub fn create_with_params(
        path: impl AsRef<Path>,
        master_password: &str,
        kdf: &KdfParams,
    ) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        if Store::open(&path)?.has_vault()? {
            return Err(VaultError::AlreadyExists(path.display().to_string()));
        }
        crate::password_policy::validate_master_password(master_password)?;
        let store = Store::open(&path)?;
        Self::create_with_store(path, store, master_password, kdf)
    }

    fn create_with_store(
        path: PathBuf,
        store: Store,
        master_password: &str,
        kdf: &KdfParams,
    ) -> Result<Self> {
        if master_password.is_empty() {
            return Err(VaultError::InvalidData("master password is empty".into()));
        }
        let salt = Crypto::random_salt();
        let secrets = Crypto::derive_secrets(master_password, &salt, kdf)?;
        let now = Utc::now().to_rfc3339();
        store.write_meta(kdf, &salt, &secrets.verifier, &now)?;
        let meta = store.load_meta()?.expect("meta just written");
        Ok(Self {
            path,
            store,
            secrets: Some(secrets),
            meta: Some(meta),
        })
    }

    pub fn open(path: impl AsRef<Path>, master_password: &str) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        if !path.exists() {
            return Err(VaultError::NotFound(path.display().to_string()));
        }
        let store = Store::open(&path)?;
        let meta = store
            .load_meta()?
            .ok_or_else(|| VaultError::NotFound(path.display().to_string()))?;
        let secrets = Crypto::derive_secrets(master_password, &meta.salt, &meta.kdf_params())?;
        if !Crypto::verify(&secrets, &meta.verifier) {
            return Err(VaultError::InvalidPassword);
        }
        Ok(Self {
            path,
            store,
            secrets: Some(secrets),
            meta: Some(meta),
        })
    }

    pub fn open_memory(master_password: &str, kdf: &KdfParams) -> Result<Self> {
        let store = Store::open_memory()?;
        Self::create_with_store(PathBuf::from(":memory:"), store, master_password, kdf)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_unlocked(&self) -> bool {
        self.secrets.is_some()
    }

    pub fn lock(&mut self) {
        self.secrets = None;
    }

    pub fn unlock(&mut self, master_password: &str) -> Result<()> {
        let meta = self
            .meta
            .clone()
            .or_else(|| self.store.load_meta().ok().flatten())
            .ok_or_else(|| VaultError::NotFound(self.path.display().to_string()))?;
        let secrets =
            Crypto::derive_secrets(master_password, &meta.salt, &meta.kdf_params())?;
        if !Crypto::verify(&secrets, &meta.verifier) {
            return Err(VaultError::InvalidPassword);
        }
        self.meta = Some(meta);
        self.secrets = Some(secrets);
        Ok(())
    }

    fn require_key(&self) -> Result<&[u8; 32]> {
        self.secrets
            .as_ref()
            .map(|s| &s.vault_key)
            .ok_or(VaultError::Locked)
    }

    pub fn add_entry(&mut self, new_entry: NewEntry) -> Result<Entry> {
        let key = self.require_key()?;
        let now = Utc::now().to_rfc3339();
        let id = Uuid::new_v4().to_string();
        let hints = new_entry.build_hints();
        let plaintext = serde_json::to_vec(&new_entry.secrets)?;
        let (ciphertext, nonce) = Crypto::encrypt(key, &plaintext)?;
        let tags_json = serde_json::to_string(&new_entry.tags)?;
        let hints_json = serde_json::to_string(&hints)?;
        let row = StoredEntryRow {
            id: id.clone(),
            kind: new_entry.kind.as_str().to_string(),
            title: new_entry.title.clone(),
            tags_json,
            folder_id: new_entry.folder_id.clone(),
            hints_json,
            ciphertext,
            nonce: nonce.to_vec(),
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        self.store.upsert_entry(&row)?;
        Ok(Entry {
            meta: EntryMeta {
                id,
                kind: new_entry.kind,
                title: new_entry.title,
                tags: new_entry.tags,
                folder_id: new_entry.folder_id,
                hints,
                created_at: now.clone(),
                updated_at: now,
            },
            secrets: new_entry.secrets,
        })
    }

    pub fn update_entry_secrets(&mut self, id: &str, secrets: EntrySecrets) -> Result<Entry> {
        let key = self.require_key()?;
        let existing = self
            .store
            .get_entry(id)?
            .ok_or_else(|| VaultError::EntryNotFound(id.to_string()))?;
        let now = Utc::now().to_rfc3339();
        let tags: Vec<String> = serde_json::from_str(&existing.tags_json).unwrap_or_default();
        let kind = EntryKind::parse(&existing.kind);
        let mut new_entry = NewEntry {
            kind,
            title: existing.title.clone(),
            tags,
            folder_id: existing.folder_id.clone(),
            secrets: secrets.clone(),
        };
        let hints = new_entry.build_hints();
        new_entry.secrets = secrets;
        let plaintext = serde_json::to_vec(&new_entry.secrets)?;
        let (ciphertext, nonce) = Crypto::encrypt(key, &plaintext)?;
        let row = StoredEntryRow {
            id: existing.id.clone(),
            kind: existing.kind.clone(),
            title: existing.title.clone(),
            tags_json: existing.tags_json.clone(),
            folder_id: existing.folder_id.clone(),
            hints_json: serde_json::to_string(&hints)?,
            ciphertext,
            nonce: nonce.to_vec(),
            created_at: existing.created_at.clone(),
            updated_at: now.clone(),
        };
        self.store.upsert_entry(&row)?;
        Ok(Entry {
            meta: EntryMeta {
                id: existing.id,
                kind,
                title: existing.title,
                tags: serde_json::from_str(&existing.tags_json).unwrap_or_default(),
                folder_id: existing.folder_id,
                hints,
                created_at: existing.created_at,
                updated_at: now,
            },
            secrets: new_entry.secrets,
        })
    }

    pub fn get_entry(&mut self, id: &str) -> Result<Entry> {
        let key = *self.require_key()?;
        let row = self
            .store
            .get_entry(id)?
            .ok_or_else(|| VaultError::EntryNotFound(id.to_string()))?;
        let plaintext = Crypto::decrypt(&key, &row.nonce, &row.ciphertext)?;
        let secrets: EntrySecrets = serde_json::from_slice(&plaintext)?;
        Ok(Entry {
            meta: row_to_meta(&row)?,
            secrets,
        })
    }

    pub fn list_entries(&self) -> Result<Vec<EntryMeta>> {
        let rows = self.store.list_entries()?;
        rows.iter().map(row_to_meta).collect()
    }

    pub fn delete_entry(&mut self, id: &str) -> Result<bool> {
        let _ = self.require_key()?;
        self.store.delete_entry(id)
    }

    /// Find entries by domain / platform hint (used by the local IME agent).
    pub fn lookup_by_hint(&mut self, hint: &str) -> Result<Vec<Entry>> {
        let key = *self.require_key()?;
        let hint = hint.trim().to_lowercase();
        let rows = if hint.is_empty() {
            self.store.list_entries()?
        } else {
            self.store.find_by_hint(&hint)?
        };
        let mut out = Vec::new();
        for row in rows {
            let plaintext = Crypto::decrypt(&key, &row.nonce, &row.ciphertext)?;
            let secrets: EntrySecrets = serde_json::from_slice(&plaintext)?;
            out.push(Entry {
                meta: row_to_meta(&row)?,
                secrets,
            });
        }
        Ok(out)
    }

    pub fn count_entries(&self) -> Result<usize> {
        Ok(self.store.list_entries()?.len())
    }

    // ---- generic encrypted documents (物品库 / 自定义集合) ------------------

    /// List every decrypted document in a collection, newest first.
    pub fn list_records(&self, collection: &str) -> Result<Vec<serde_json::Value>> {
        let key = *self.require_key()?;
        let name = validate_collection(collection)?;
        let rows = self.store.list_records(name)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let plaintext = Crypto::decrypt(&key, &row.nonce, &row.ciphertext)?;
            let mut value: serde_json::Value = serde_json::from_slice(&plaintext)?;
            // Guarantee the document carries its own id so the UI can key on it.
            if let Some(obj) = value.as_object_mut() {
                obj.entry("id").or_insert(serde_json::Value::String(row.id.clone()));
                obj.entry("createdAt").or_insert(serde_json::Value::String(row.created_at.clone()));
                obj.insert(
                    "updatedAt".into(),
                    serde_json::Value::String(row.updated_at.clone()),
                );
            }
            out.push(value);
        }
        Ok(out)
    }

    /// Insert or replace one document. Returns the effective id.
    pub fn put_record(
        &mut self,
        collection: &str,
        id: Option<&str>,
        value: &serde_json::Value,
    ) -> Result<String> {
        let key = self.require_key()?;
        let name = validate_collection(collection)?;
        let id = match id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(s) => s.to_string(),
            None => Uuid::new_v4().to_string(),
        };
        let now = Utc::now().to_rfc3339();
        let created_at = self
            .store
            .get_record(name, &id)?
            .map(|r| r.created_at)
            .unwrap_or_else(|| now.clone());
        let plaintext = serde_json::to_vec(value)?;
        let (ciphertext, nonce) = Crypto::encrypt(&key, &plaintext)?;
        self.store.upsert_record(&crate::store::StoredRecordRow {
            collection: name.to_string(),
            id: id.clone(),
            ciphertext,
            nonce: nonce.to_vec(),
            created_at,
            updated_at: now,
        })?;
        Ok(id)
    }

    pub fn delete_record(&mut self, collection: &str, id: &str) -> Result<bool> {
        let _ = self.require_key()?;
        let name = validate_collection(collection)?;
        self.store.delete_record(name, id)
    }

    pub fn clear_records(&mut self, collection: &str) -> Result<usize> {
        let _ = self.require_key()?;
        let name = validate_collection(collection)?;
        self.store.clear_records(name)
    }

    /// Read-modify-write a single collection with one decryption pass. Used by
    /// the 物品库 bulk save (it keeps a handful of collections in sync).
    pub fn count_records(&self, collection: &str) -> Result<usize> {
        let _ = self.require_key()?;
        let name = validate_collection(collection)?;
        Ok(self.store.list_records(name)?.len())
    }
}

/// Collection names are part of the SQL key, so keep them boring.
fn validate_collection(collection: &str) -> Result<&str> {
    let ok = !collection.is_empty()
        && collection.len() <= 40
        && collection
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if ok {
        Ok(collection)
    } else {
        Err(VaultError::InvalidData(format!(
            "invalid collection name: {collection}"
        )))
    }
}

fn row_to_meta(row: &StoredEntryRow) -> Result<EntryMeta> {
    Ok(EntryMeta {
        id: row.id.clone(),
        kind: EntryKind::parse(&row.kind),
        title: row.title.clone(),
        tags: serde_json::from_str(&row.tags_json).unwrap_or_default(),
        folder_id: row.folder_id.clone(),
        hints: serde_json::from_str(&row.hints_json).unwrap_or_default(),
        created_at: row.created_at.clone(),
        updated_at: row.updated_at.clone(),
    })
}
