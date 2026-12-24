use vault_core::{
    import::bitwarden::import_bitwarden_json, AssetData, EntryKind, EntrySecrets, KdfParams,
    NewEntry, Vault,
};

fn sample_entry(title: &str, url: &str) -> NewEntry {
    NewEntry {
        kind: EntryKind::WebsiteAccount,
        title: title.into(),
        tags: vec!["owned".into()],
        folder_id: None,
        secrets: EntrySecrets {
            username: Some("liufen".into()),
            password: Some("secret".into()),
            urls: vec![url.into()],
            asset: AssetData {
                platform: Some("flarum".into()),
                ..Default::default()
            },
            ..Default::default()
        },
    }
}

#[test]
fn create_unlock_crud_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.daa");
    let mut vault = Vault::create_with_params(&path, "Master-Pw-2026!x", &KdfParams::test()).unwrap();
    assert!(vault.is_unlocked());

    let entry = vault
        .add_entry(sample_entry("bbs.cathi.cn", "https://bbs.cathi.cn/"))
        .unwrap();
    assert_eq!(vault.count_entries().unwrap(), 1);

    let got = vault.get_entry(&entry.meta.id).unwrap();
    assert_eq!(got.secrets.username.as_deref(), Some("liufen"));
    assert!(got.meta.hints.iter().any(|h| h == "bbs.cathi.cn"));

    vault.lock();
    assert!(!vault.is_unlocked());
    assert!(vault.get_entry(&entry.meta.id).is_err());

    assert!(vault.unlock("wrong").is_err());
    vault.unlock("Master-Pw-2026!x").unwrap();

    let mut secrets = got.secrets.clone();
    secrets.password = Some("rotated".into());
    let updated = vault.update_entry_secrets(&entry.meta.id, secrets).unwrap();
    assert_eq!(updated.secrets.password.as_deref(), Some("rotated"));

    let hits = vault.lookup_by_hint("bbs.cathi.cn").unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].meta.id, entry.meta.id);

    assert!(vault.delete_entry(&entry.meta.id).unwrap());
    assert_eq!(vault.count_entries().unwrap(), 0);
}

#[test]
fn wrong_password_cannot_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.daa");
    {
        let _vault =
            Vault::create_with_params(&path, "Correct-Pw-2026!x", &KdfParams::test()).unwrap();
    }
    assert!(matches!(
        Vault::open(&path, "bad-pw"),
        Err(vault_core::VaultError::InvalidPassword)
    ));
    let vault = Vault::open(&path, "Correct-Pw-2026!x").unwrap();
    assert!(vault.is_unlocked());
}

#[test]
fn import_bitwarden_then_lookup() {
    let json = r#"{
      "encrypted": false,
      "items": [{
        "type": 1,
        "name": "blogyinqin",
        "login": {
          "username": "liufen",
          "password": "blog-pw",
          "uris": [{"uri": "http://localhost:3001/admin"}]
        },
        "tags": ["site"]
      }]
    }"#;
    let report = import_bitwarden_json(json).unwrap();
    let mut vault = Vault::open_memory("pw", &KdfParams::test()).unwrap();
    for e in report.entries {
        vault.add_entry(e).unwrap();
    }
    let hits = vault.lookup_by_hint("blogyinqin").unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].secrets.username.as_deref(), Some("liufen"));
}

#[test]
fn records_collection_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault-records.daa");
    let mut vault = Vault::create_with_params(&path, "Master-Pw-2026!x", &KdfParams::test()).unwrap();

    let material = serde_json::json!({
        "id": "m1",
        "name": "亚克力板",
        "quantity": 12,
        "price": 8.5,
        "unit": "张",
        "customFields": { "厚度": "3mm" },
    });
    let id = vault.put_record("materials", Some("m1"), &material).unwrap();
    assert_eq!(id, "m1");
    assert_eq!(vault.count_records("materials").unwrap(), 1);

    let list = vault.list_records("materials").unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["name"], "亚克力板");
    assert!(list[0]["updatedAt"].is_string());

    // Overwrite keeps one row.
    vault.put_record("materials", Some("m1"), &material).unwrap();
    assert_eq!(vault.count_records("materials").unwrap(), 1);

    // Collections are isolated.
    assert_eq!(vault.count_records("products").unwrap(), 0);

    // Reopen: data survives and decrypts with the same master password.
    let mut reopened = Vault::open(&path, "Master-Pw-2026!x").unwrap();
    assert_eq!(reopened.list_records("materials").unwrap().len(), 1);

    assert!(reopened.delete_record("materials", "m1").unwrap());
    assert_eq!(reopened.count_records("materials").unwrap(), 0);
    assert!(reopened.put_record("Bad Name!", None, &material).is_err());
}
