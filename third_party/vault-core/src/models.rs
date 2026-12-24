use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Password,
    ApiKey,
    BankCard,
    IdCard,
    Contact,
    PlatformAccount,
    GameAccount,
    WebsiteAccount,
    ServerSsh,
    Note,
    Totp,
    Subscription,
    Device,
    Other,
}

impl EntryKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::ApiKey => "api_key",
            Self::BankCard => "bank_card",
            Self::IdCard => "id_card",
            Self::Contact => "contact",
            Self::PlatformAccount => "platform_account",
            Self::GameAccount => "game_account",
            Self::WebsiteAccount => "website_account",
            Self::ServerSsh => "server_ssh",
            Self::Note => "note",
            Self::Totp => "totp",
            Self::Subscription => "subscription",
            Self::Device => "device",
            Self::Other => "other",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "password" => Self::Password,
            "api_key" => Self::ApiKey,
            "bank_card" => Self::BankCard,
            "id_card" => Self::IdCard,
            "contact" => Self::Contact,
            "platform_account" => Self::PlatformAccount,
            "game_account" => Self::GameAccount,
            "website_account" => Self::WebsiteAccount,
            "server_ssh" => Self::ServerSsh,
            "note" => Self::Note,
            "totp" => Self::Totp,
            "subscription" => Self::Subscription,
            "device" => Self::Device,
            _ => Self::Other,
        }
    }
}

/// Structured payload for game / platform digital assets.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AssetData {
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub game_uid: Option<String>,
    #[serde(default)]
    pub server: Option<String>,
    #[serde(default)]
    pub role_name: Option<String>,
    #[serde(default)]
    pub level: Option<String>,
    #[serde(default)]
    pub bind_email: Option<String>,
    #[serde(default)]
    pub bind_phone: Option<String>,
    #[serde(default)]
    pub extra: BTreeMap<String, String>,
}

/// Decrypted entry body. Never write this to disk unencrypted.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EntrySecrets {
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub totp_secret: Option<String>,
    #[serde(default)]
    pub urls: Vec<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub recovery_codes: Vec<String>,
    #[serde(default)]
    pub asset: AssetData,
    #[serde(default)]
    pub custom_fields: BTreeMap<String, String>,
}

/// Public index metadata stored in plaintext for listing/search.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntryMeta {
    pub id: String,
    pub kind: EntryKind,
    pub title: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub folder_id: Option<String>,
    #[serde(default)]
    pub hints: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub meta: EntryMeta,
    pub secrets: EntrySecrets,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewEntry {
    pub kind: EntryKind,
    pub title: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub folder_id: Option<String>,
    #[serde(default)]
    pub secrets: EntrySecrets,
}

impl NewEntry {
    pub fn build_hints(&self) -> Vec<String> {
        let mut hints = Vec::new();
        for url in &self.secrets.urls {
            if let Some(host) = url_host(url) {
                if !hints.contains(&host) {
                    hints.push(host);
                }
            }
        }
        if let Some(platform) = &self.secrets.asset.platform {
            let p = platform.to_lowercase();
            if !hints.contains(&p) {
                hints.push(p);
            }
        }
        hints
    }
}

pub fn url_host(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let no_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    let host = no_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or(host);
    let host = host.split(':').next().unwrap_or(host);
    if host.is_empty() {
        None
    } else {
        Some(host.to_lowercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hints_extract_hosts() {
        let secrets = EntrySecrets {
            urls: vec!["https://bbs.cathi.cn/login".into()],
            asset: AssetData {
                platform: Some("Flarum".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let ne = NewEntry {
            kind: EntryKind::WebsiteAccount,
            title: "bbs".into(),
            tags: vec![],
            folder_id: None,
            secrets,
        };
        let hints = ne.build_hints();
        assert!(hints.contains(&"bbs.cathi.cn".to_string()));
        assert!(hints.contains(&"flarum".to_string()));
    }
}
