use std::collections::BTreeMap;
use std::io::Cursor;

use keepass::{db::GroupRef, Database, DatabaseKey};

use crate::error::{Result, VaultError};
use crate::import::ImportReport;
use crate::models::{EntryKind, EntrySecrets, NewEntry};

/// Import a KeePass KDBX 3.1 / KDBX 4 database (password-only key).
///
/// Keyfile / YubiKey databases are not accepted here: the password flows
/// through the same unlock UX as the vault itself, and we never ask the user
/// to hand us a second secret file.
pub fn import_kdbx(bytes: &[u8], password: &str) -> Result<ImportReport> {
    if !looks_like_kdbx(bytes) {
        return Err(VaultError::Import(
            "not a KeePass KDBX file (bad signature)".into(),
        ));
    }
    let mut cursor = Cursor::new(bytes);
    let key = DatabaseKey::new().with_password(password);
    let db = Database::open(&mut cursor, key).map_err(|e| {
        VaultError::Import(format!("KDBX open failed (wrong password or corrupt file): {e}"))
    })?;

    let mut report = ImportReport::default();
    collect_group(&db.root(), &[], &mut report);
    if report.entries.is_empty() {
        report
            .notes
            .push("database opened but contained no importable entries".into());
    }
    Ok(report)
}

/// Recursively walk groups; `path` accumulates parent group names as tags.
fn collect_group(group: &GroupRef<'_>, path: &[String], report: &mut ImportReport) {
    let mut here = path.to_vec();
    let name = group.name.trim();
    if !name.is_empty() && !name.eq_ignore_ascii_case("root") {
        here.push(name.to_string());
    }

    for entry in group.entries() {
        let title = entry.get_title().unwrap_or("").trim().to_string();
        let username = entry.get_username().unwrap_or("").trim().to_string();
        let password = entry.get_password().unwrap_or("").to_string();
        if title.is_empty() && username.is_empty() && password.is_empty() {
            report.skipped += 1;
            continue;
        }

        let url = entry.get_url().unwrap_or("").trim().to_string();
        let notes = entry.get("Notes").unwrap_or("").trim().to_string();
        let totp = entry
            .get("otp")
            .or_else(|| entry.get("TOTP Seed"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let mut secrets = EntrySecrets {
            username: if username.is_empty() { None } else { Some(username.clone()) },
            password: if password.is_empty() { None } else { Some(password.clone()) },
            totp_secret: totp,
            urls: if url.is_empty() { vec![] } else { vec![url.clone()] },
            notes: if notes.is_empty() { None } else { Some(notes) },
            ..Default::default()
        };

        // Carry over extra custom fields (skip ones already mapped above).
        let mut custom: BTreeMap<String, String> = BTreeMap::new();
        for (key, value) in &entry.fields {
            let k = key.as_str();
            if matches!(
                k.to_ascii_lowercase().as_str(),
                "title" | "username" | "user name" | "password" | "url" | "notes" | "otp"
            ) {
                continue;
            }
            let v = value.as_str();
            if !v.is_empty() {
                custom.insert(k.to_string(), v.to_string());
            }
        }
        secrets.custom_fields = custom;

        let kind = if secrets.totp_secret.is_some() && username.is_empty() && password.is_empty() {
            EntryKind::Totp
        } else if url.contains("ssh://") || username.eq_ignore_ascii_case("root") {
            EntryKind::ServerSsh
        } else if !url.is_empty() {
            EntryKind::WebsiteAccount
        } else {
            EntryKind::Other
        };

        report.entries.push(NewEntry {
            kind,
            title: if title.is_empty() { "Untitled".into() } else { title },
            tags: here.clone(),
            folder_id: None,
            secrets,
        });
    }

    for child in group.groups() {
        collect_group(&child, &here, report);
    }
}

/// Detect whether a file looks like KDBX (signature 0x9AA2D903 0xB54BFB67).
pub fn looks_like_kdbx(bytes: &[u8]) -> bool {
    bytes.len() >= 8
        && bytes[0..4] == [0x03, 0xD9, 0xA2, 0x9A]
        && bytes[4..8] == [0x67, 0xFB, 0x4B, 0xB5]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_kdbx_signature() {
        let mut buf = vec![0u8; 16];
        buf[0..4].copy_from_slice(&[0x03, 0xD9, 0xA2, 0x9A]);
        buf[4..8].copy_from_slice(&[0x67, 0xFB, 0x4B, 0xB5]);
        assert!(looks_like_kdbx(&buf));
        assert!(!looks_like_kdbx(b"not kdbx"));
    }

    #[test]
    fn rejects_non_kdbx_input() {
        assert!(import_kdbx(b"x", "pw").is_err());
        assert!(import_kdbx(&[0u8; 32], "pw").is_err());
    }

    /// Build a KDBX4 database with the keepass crate, then round-trip it
    /// through our importer (enabled via dev-dependency `save_kdbx4` feature).
    #[test]
    fn roundtrip_kdbx4() {
        use keepass::db::{EntryMut, GroupMut};
        let mut db = Database::new();
        {
            let mut root: GroupMut<'_> = db.root_mut();
            let mut e: EntryMut<'_> = root.add_entry();
            e.set_unprotected("Title", "GitHub");
            e.set_unprotected("UserName", "liufen");
            e.set_protected("Password", "p@ssw0rd");
            e.set_unprotected("URL", "https://github.com");
            e.set_unprotected("otp", "JBSWY3DPEHPK3PXP");
        }
        let mut buf = Vec::new();
        db.save(&mut buf, DatabaseKey::new().with_password("fixture-pw"))
            .expect("write fixture kdbx4");
        assert!(looks_like_kdbx(&buf));

        let report = import_kdbx(&buf, "fixture-pw").unwrap();
        assert_eq!(report.entries.len(), 1, "notes: {:?}", report.notes);
        let e = &report.entries[0];
        assert_eq!(e.title, "GitHub");
        assert_eq!(e.secrets.password.as_deref(), Some("p@ssw0rd"));
        assert_eq!(e.secrets.totp_secret.as_deref(), Some("JBSWY3DPEHPK3PXP"));
        assert!(e.secrets.urls.iter().any(|u| u.contains("github.com")));

        // Wrong password must not silently import anything.
        assert!(import_kdbx(&buf, "wrong-pw").is_err());
    }
}
