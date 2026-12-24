//! 密码保险箱 ↔ 数字身份（DAA）桥。
//!
//! 输入法自己用 KeePass `.kdbx`（`src/vault.rs`），数字身份桌面端用
//! SQLite + Argon2id + AES-256-GCM（`vault-core`）。两边各有一套加密，
//! 不可能"同一份文件两种格式"，所以联动做成**双向搬运**：
//!
//! - `export_entries`：把输入法里已解锁的条目写进 DAA 库（没有库就就地新建）；
//!   已有同名条目则更新密码等字段，不制造重复。
//! - `import_entries`：把 DAA 库里的条目读出来交给输入法保险箱。
//!
//! 字段映射：分组路径 → DAA 的 `tags`（DAA 没有分组概念，tag 是它的自由分类）；
//! 有 URL 的记 `website_account`，否则 `other`；`url` 只取第一条放进 `urls`。
//!
//! 复用 DAA 的 `vault-core` crate 而不是自己再实现一套 Argon2id/AES：
//! 格式一旦分叉，两边都解不开对方的库。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vault_core::{EntryKind, EntrySecrets, NewEntry, Vault, VaultError};

use crate::vault::EntryFull;

/// DAA 默认库位置，必须与数字身份桌面端一致：
/// `DAA_HOME` → `%LOCALAPPDATA%\DAA\daa-vault.sqlite` → `%USERPROFILE%\.daa`。
///
/// 旧实现固定用 `%USERPROFILE%\.daa`，但桌面端在 Windows 上默认写
/// `%LOCALAPPDATA%\DAA`。结果输入法打开的是另一份旧库，用户输入桌面端
/// 正确主密码仍会报“主密码错误”。
pub fn default_daa_path() -> PathBuf {
    if let Some(home) = std::env::var_os("DAA_HOME") {
        return PathBuf::from(home).join("daa-vault.sqlite");
    }
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(local).join("DAA").join("daa-vault.sqlite");
    }
    let base = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_else(|_| ".".to_string());
    Path::new(&base).join(".daa").join("daa-vault.sqlite")
}

fn kind_of(url: &str) -> EntryKind {
    if url.trim().is_empty() {
        EntryKind::Other
    } else {
        EntryKind::WebsiteAccount
    }
}

fn secrets_of(e: &EntryFull) -> EntrySecrets {
    EntrySecrets {
        username: if e.username.is_empty() {
            None
        } else {
            Some(e.username.clone())
        },
        password: if e.password.is_empty() {
            None
        } else {
            Some(e.password.clone())
        },
        totp_secret: None,
        urls: if e.url.trim().is_empty() {
            Vec::new()
        } else {
            vec![e.url.clone()]
        },
        notes: if e.notes.is_empty() {
            None
        } else {
            Some(e.notes.clone())
        },
        recovery_codes: Vec::new(),
        asset: Default::default(),
        custom_fields: Default::default(),
    }
}

fn open_error(path: &Path, e: VaultError) -> String {
    match e {
        VaultError::InvalidPassword => format!(
            "DAA 库主密码错误（当前路径：{}）。请确认这里打开的是数字身份桌面端正在用的档案",
            path.display()
        ),
        other => other.to_string(),
    }
}

/// 打开已有 DAA 库；不存在则新建。主密码策略由 `vault-core` 决定（≥12 位）。
fn open_or_create(path: &Path, master_password: &str) -> Result<Vault, String> {
    if path.exists() && std::fs::metadata(path).map(|m| m.len() > 0).unwrap_or(false) {
        Vault::open(path, master_password).map_err(|e| open_error(path, e))
    } else {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        Vault::create(path, master_password).map_err(|e| e.to_string())
    }
}

/// 输入法条目 → DAA 库。返回（新增, 更新）条数。
///
/// 匹配规则：同 `title` 且同 `tags`（即同分组路径）视为同一条目，只更新密钥字段。
pub fn export_entries(
    daa_path: &Path,
    master_password: &str,
    entries: &[EntryFull],
) -> Result<(usize, usize), String> {
    let mut vault = open_or_create(daa_path, master_password)?;
    let existing = vault.list_entries().map_err(|e| e.to_string())?;
    let mut added = 0usize;
    let mut updated = 0usize;
    for e in entries {
        let tags = e.group_path.clone();
        let hit = existing
            .iter()
            .find(|m| m.title == e.title && m.tags == tags)
            .map(|m| m.id.clone());
        match hit {
            Some(id) => {
                // 只更新密钥字段：kind/title/tags 保持原样，避免破坏 DAA 端的分类
                vault
                    .update_entry_secrets(&id, secrets_of(e))
                    .map_err(|err| err.to_string())?;
                updated += 1;
            }
            None => {
                vault
                    .add_entry(NewEntry {
                        kind: kind_of(&e.url),
                        title: e.title.clone(),
                        tags,
                        folder_id: None,
                        secrets: secrets_of(e),
                    })
                    .map_err(|err| err.to_string())?;
                added += 1;
            }
        }
    }
    Ok((added, updated))
}

/// DAA 库 → 输入法条目。`tags` 还原成分组路径；没有 tags 的归到 `["DAA"]`。
pub fn import_entries(daa_path: &Path, master_password: &str) -> Result<Vec<EntryFull>, String> {
    let mut vault = Vault::open(daa_path, master_password)
        .map_err(|e| open_error(daa_path, e))?;
    let metas = vault.list_entries().map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(metas.len());
    for m in metas {
        let entry = vault.get_entry(&m.id).map_err(|e| e.to_string())?;
        let s = entry.secrets;
        let group_path = if m.tags.is_empty() {
            vec!["DAA".to_string()]
        } else {
            m.tags.clone()
        };
        out.push(EntryFull {
            title: m.title,
            username: s.username.unwrap_or_default(),
            password: s.password.unwrap_or_default(),
            url: s.urls.first().cloned().unwrap_or_default(),
            notes: s.notes.unwrap_or_default(),
            group_path,
        });
    }
    Ok(out)
}

/// One credential selected by the user inside DAA.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaaAccess {
    pub request_id: String,
    pub id: String,
    pub username: Option<String>,
    pub password: Option<String>,
    pub totp_secret: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AgentEndpoint {
    port: Option<u16>,
    token: Option<String>,
    unlocked: Option<bool>,
}

#[derive(Debug, Serialize)]
struct AgentRequest<'a> {
    hint: &'a str,
    purpose: &'a str,
}

#[derive(Debug, Deserialize)]
struct AgentError {
    error: String,
}

fn agent_endpoint_path() -> PathBuf {
    let base = std::env::var("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."));
    base.join(".daa").join("agent-endpoint.json")
}

/// Ask the running DAA desktop app for credentials for `hint` (domain/app).
/// `hint` may be empty: then DAA lists recent entries and the user chooses.
/// The caller deliberately does not choose an entry: DAA shows candidates and
/// the user selects which entry + fields to release.
pub fn request_access(hint: &str) -> Result<DaaAccess, String> {
    let hint = hint.trim();
    let raw = std::fs::read_to_string(agent_endpoint_path())
        .map_err(|_| "数字身份未运行或尚未解锁，请先打开数字身份".to_string())?;
    let ep: AgentEndpoint = serde_json::from_str(&raw)
        .map_err(|_| "数字身份端点文件损坏，请重启数字身份".to_string())?;
    if ep.unlocked == Some(false) || ep.token.as_deref().unwrap_or("").is_empty() {
        return Err("数字身份已锁定，请先在数字身份里解锁".into());
    }
    let port = ep.port.ok_or_else(|| "数字身份服务尚未启动".to_string())?;
    let token = ep.token.unwrap_or_default();

    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(200))
        .build()
        .map_err(|e| format!("创建请求失败：{e}"))?;
    let resp = client
        .post(format!("http://127.0.0.1:{port}/v1/request"))
        .bearer_auth(&token)
        .header("X-DAA-Client", "dadashurufa")
        .json(&AgentRequest {
            hint,
            purpose: "login_fill",
        })
        .send()
        .map_err(|e| format!("无法连接数字身份：{e}"))?;

    let status = resp.status();
    if !status.is_success() {
        let msg = resp
            .json::<AgentError>()
            .map(|e| e.error)
            .unwrap_or_else(|_| format!("数字身份返回 HTTP {status}"));
        return Err(msg);
    }
    resp.json::<DaaAccess>()
        .map_err(|e| format!("数字身份返回格式异常：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_path(tag: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dada_vault_daa_{}_{}.sqlite",
            tag,
            std::process::id()
        ));
        let _ = std::fs::remove_file(&p);
        p
    }

    fn sample() -> Vec<EntryFull> {
        vec![
            EntryFull {
                title: "bbs.cathi.cn".into(),
                username: "liufen".into(),
                password: "pw-1".into(),
                url: "https://bbs.cathi.cn/".into(),
                notes: "论坛".into(),
                group_path: vec!["网站".into()],
            },
            EntryFull {
                title: "Steam".into(),
                username: "cathi".into(),
                password: "pw-2".into(),
                url: String::new(),
                notes: String::new(),
                group_path: vec!["游戏".into(), "Steam".into()],
            },
        ]
    }

    /// 往返：导出到 DAA 库 → 再导入 → 字段与分组路径不丢。
    #[test]
    fn daa_roundtrip_keeps_fields() {
        let path = tmp_path("roundtrip");
        let entries = sample();
        let (added, updated) = export_entries(&path, "master-pw-123456", &entries).unwrap();
        assert_eq!((added, updated), (2, 0));
        // 再导一次：应全部走更新，不新增重复
        let (a2, u2) = export_entries(&path, "master-pw-123456", &entries).unwrap();
        assert_eq!((a2, u2), (0, 2), "重复导出不应产生新条目");

        let back = import_entries(&path, "master-pw-123456").unwrap();
        assert_eq!(back.len(), 2);
        let b = back.iter().find(|e| e.title == "bbs.cathi.cn").unwrap();
        assert_eq!(b.username, "liufen");
        assert_eq!(b.password, "pw-1");
        assert_eq!(b.url, "https://bbs.cathi.cn/");
        assert_eq!(b.group_path, vec!["网站".to_string()]);
        let s = back.iter().find(|e| e.title == "Steam").unwrap();
        assert_eq!(s.group_path, vec!["游戏".to_string(), "Steam".to_string()]);
        let _ = std::fs::remove_file(&path);
    }

    /// 密码错 → 明确报错，不静默当空库处理。
    #[test]
    fn daa_wrong_password_errors() {
        let path = tmp_path("wrongpw");
        export_entries(&path, "master-pw-123456", &sample()).unwrap();
        assert!(import_entries(&path, "not-the-password").is_err());
        let _ = std::fs::remove_file(&path);
    }
}
