use serde::Deserialize;

use crate::error::{Result, VaultError};
use crate::import::ImportReport;
use crate::models::{AssetData, EntryKind, EntrySecrets, NewEntry};

#[derive(Debug, Deserialize)]
struct BwExport {
    #[serde(default)]
    encrypted: Option<bool>,
    #[serde(default)]
    items: Vec<BwItem>,
}

#[derive(Debug, Deserialize)]
struct BwItem {
    #[serde(rename = "type")]
    item_type: Option<u8>,
    name: Option<String>,
    notes: Option<String>,
    login: Option<BwLogin>,
    #[serde(default)]
    _secure_note: Option<serde_json::Value>,
    #[serde(default)]
    fields: Vec<BwField>,
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct BwLogin {
    username: Option<String>,
    password: Option<String>,
    totp: Option<String>,
    #[serde(default)]
    uris: Vec<BwUri>,
}

#[derive(Debug, Deserialize)]
struct BwUri {
    uri: Option<String>,
}

#[derive(Debug, Deserialize)]
struct BwField {
    name: Option<String>,
    value: Option<String>,
}

/// Import Bitwarden unencrypted JSON export.
pub fn import_bitwarden_json(json: &str) -> Result<ImportReport> {
    let export: BwExport = serde_json::from_str(json)
        .map_err(|e| VaultError::Import(format!("bitwarden json: {e}")))?;
    if export.encrypted.unwrap_or(false) {
        return Err(VaultError::Import(
            "bitwarden export is encrypted; export unencrypted JSON first".into(),
        ));
    }

    let mut report = ImportReport::default();
    for item in export.items {
        let title = item
            .name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Untitled".into());
        let tags = item.tags.clone();
        let mut custom_fields = std::collections::BTreeMap::new();
        for field in &item.fields {
            if let (Some(n), Some(v)) = (&field.name, &field.value) {
                if !n.is_empty() {
                    custom_fields.insert(n.clone(), v.clone());
                }
            }
        }

        match item.item_type.unwrap_or(1) {
            1 => {
                let login = item.login.unwrap_or(BwLogin {
                    username: None,
                    password: None,
                    totp: None,
                    uris: vec![],
                });
                let urls: Vec<String> = login
                    .uris
                    .iter()
                    .filter_map(|u| u.uri.clone())
                    .collect();
                let platform = urls
                    .first()
                    .and_then(|u| crate::models::url_host(u));
                report.entries.push(NewEntry {
                    kind: if urls.iter().any(|u| {
                        u.contains("bbs.") || u.contains("forum") || u.contains("flarum")
                    }) {
                        EntryKind::WebsiteAccount
                    } else {
                        EntryKind::PlatformAccount
                    },
                    title,
                    tags,
                    folder_id: None,
                    secrets: EntrySecrets {
                        username: login.username,
                        password: login.password,
                        totp_secret: login.totp.filter(|t| !t.is_empty()),
                        urls,
                        notes: item.notes,
                        recovery_codes: vec![],
                        asset: AssetData {
                            platform,
                            ..Default::default()
                        },
                        custom_fields,
                    },
                });
            }
            2 => {
                report.entries.push(NewEntry {
                    kind: EntryKind::Note,
                    title,
                    tags,
                    folder_id: None,
                    secrets: EntrySecrets {
                        notes: item.notes,
                        custom_fields,
                        ..Default::default()
                    },
                });
            }
            4 => {
                // identity — keep as note-like custom fields
                report.entries.push(NewEntry {
                    kind: EntryKind::Other,
                    title,
                    tags,
                    folder_id: None,
                    secrets: EntrySecrets {
                        notes: item.notes,
                        custom_fields,
                        ..Default::default()
                    },
                });
            }
            _ => {
                report.skipped += 1;
                report
                    .notes
                    .push(format!("skipped unsupported bitwarden type for '{title}'"));
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_sample_bitwarden_json() {
        let json = r#"{
          "encrypted": false,
          "items": [
            {
              "type": 1,
              "name": "bbs.cathi.cn",
              "notes": "forum",
              "login": {
                "username": "liufen",
                "password": "x",
                "totp": null,
                "uris": [{"uri": "https://bbs.cathi.cn/"}]
              },
              "tags": ["forum"]
            },
            {
              "type": 2,
              "name": "note",
              "notes": "hello"
            }
          ]
        }"#;
        let report = import_bitwarden_json(json).unwrap();
        assert_eq!(report.entries.len(), 2);
        assert_eq!(report.entries[0].title, "bbs.cathi.cn");
        assert_eq!(
            report.entries[0].secrets.username.as_deref(),
            Some("liufen")
        );
    }
}
