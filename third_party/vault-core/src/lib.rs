//! Digital Asset Account — encrypted vault core.
//!
//! Layering:
//! - [`crypto`]: Argon2id + HKDF + AES-256-GCM
//! - [`models`]: entry / asset data model
//! - [`store`]: SQLite persistence (ciphertext at rest)
//! - [`vault`]: unlocked vault API
//! - [`import`]: Bitwarden JSON / KeePass (stub)

pub mod crypto;
pub mod error;
pub mod import;
pub mod password_policy;
pub mod models;
pub mod totp;

// SQLite-backed persistence is native-only. Web/WASM builds turn this off via
// `default-features = false`, keeping the pure-crypto layer wasm-compatible.
#[cfg(feature = "native-store")]
pub mod store;
#[cfg(feature = "native-store")]
pub mod vault;

pub use crypto::{Crypto, KdfParams};
pub use error::{Result, VaultError};
pub use import::ImportReport;
pub use password_policy::validate_master_password;
pub use totp::{generate_totp, seconds_remaining};
pub use models::{url_host, AssetData, Entry, EntryKind, EntryMeta, EntrySecrets, NewEntry};
#[cfg(feature = "native-store")]
pub use vault::Vault;
