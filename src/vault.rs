//! 密码保险箱：KeePass kdbx4 存储 + 主密码解锁 + 条目/分组管理。
//!
//! - 存储文件为标准 `.kdbx`（Argon2d 密钥派生 + AES/ChaCha20 加密，端到端加密）；
//! - 多端同步只传输密文字节（走现有 dadasync 通道），本地主密码解不开则拒绝导入；
//! - 主密码仅在解锁后保留在内存，`lock()` 时清除；保存/导出时用于重新加密。
//! - 分组支持多级路径（如 ["银行卡", "招行"]），条目按 (组路径, 标题) 定位。

use keepass::db::fields;
use keepass::{Database, DatabaseKey};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// 条目摘要（不含密码，用于列表展示）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryInfo {
    pub title: String,
    pub username: String,
    pub url: String,
    /// 所属分组路径（不含根组）
    pub group_path: Vec<String>,
}

/// 条目完整字段（含密码/备注，仅解锁后取用）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryFull {
    pub title: String,
    pub username: String,
    pub password: String,
    pub url: String,
    pub notes: String,
    pub group_path: Vec<String>,
}

/// 分组摘要
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupInfo {
    pub name: String,
    pub path: Vec<String>,
    pub entry_count: usize,
}

/// 保险箱操作错误
#[derive(Debug)]
pub enum VaultError {
    Io(std::io::Error),
    Keepass(String),
    /// 未解锁
    Locked,
    /// 主密码错误 / 文件非 kdbx / 导入密文无法用本地主密码解开
    WrongPassword,
    /// 目标不存在
    NotFound(String),
    /// 已存在（同名条目/分组）
    Exists(String),
    /// 主密码过短等参数问题
    Invalid(String),
}

impl std::fmt::Display for VaultError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VaultError::Io(e) => write!(f, "IO: {}", e),
            VaultError::Keepass(e) => write!(f, "kdbx: {}", e),
            VaultError::Locked => write!(f, "保险箱未解锁"),
            VaultError::WrongPassword => write!(f, "主密码错误或文件无法解开"),
            VaultError::NotFound(s) => write!(f, "未找到: {}", s),
            VaultError::Exists(s) => write!(f, "已存在: {}", s),
            VaultError::Invalid(s) => write!(f, "参数无效: {}", s),
        }
    }
}

impl std::error::Error for VaultError {}

impl From<std::io::Error> for VaultError {
    fn from(e: std::io::Error) -> Self {
        VaultError::Io(e)
    }
}

/// 密码保险箱
pub struct Vault {
    path: PathBuf,
    db: Option<Database>,
    password: Option<String>,
}

/// 保险箱状态快照（HTTP /vault/status 用）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultStatus {
    pub exists: bool,
    pub unlocked: bool,
    pub entry_count: usize,
    pub group_count: usize,
}

/// 线程安全的保险箱服务：HTTP 端点与同步收发共用同一实例
pub struct VaultService {
    path: PathBuf,
    inner: std::sync::Mutex<Option<Vault>>,
}

impl VaultService {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            inner: std::sync::Mutex::new(None),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 当前状态（文件是否存在 / 是否解锁 / 条目与分组数）
    pub fn status(&self) -> VaultStatus {
        let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        match guard.as_ref() {
            Some(v) => {
                let (entries, groups) = if v.is_unlocked() {
                    (
                        v.list_entries().map(|l| l.len()).unwrap_or(0),
                        v.list_groups().map(|l| l.len()).unwrap_or(0),
                    )
                } else {
                    (0, 0)
                };
                VaultStatus {
                    exists: true,
                    unlocked: v.is_unlocked(),
                    entry_count: entries,
                    group_count: groups,
                }
            }
            None => VaultStatus {
                exists: self.path.exists(),
                unlocked: false,
                entry_count: 0,
                group_count: 0,
            },
        }
    }

    /// 解锁已有库
    pub fn unlock(&self, password: &str) -> Result<(), VaultError> {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if guard.is_some() {
            return Err(VaultError::Exists("保险箱已解锁，请先锁定".to_string()));
        }
        *guard = Some(Vault::open(&self.path, password)?);
        Ok(())
    }

    /// 新建库（覆盖旧文件）
    pub fn create(&self, password: &str) -> Result<(), VaultError> {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if guard.is_some() {
            return Err(VaultError::Exists("保险箱已解锁，请先锁定".to_string()));
        }
        *guard = Some(Vault::create(&self.path, password)?);
        Ok(())
    }

    /// 锁定（清空内存态）
    pub fn lock(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            if let Some(v) = guard.as_mut() {
                v.lock();
            }
            *guard = None;
        }
    }

    /// 读操作：解锁时执行闭包
    pub fn with_ref<T>(&self, f: impl FnOnce(&Vault) -> T) -> Result<T, VaultError> {
        let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let v = guard.as_ref().ok_or(VaultError::Locked)?;
        Ok(f(v))
    }

    /// 写操作：解锁时执行闭包
    pub fn with_mut<T>(&self, f: impl FnOnce(&mut Vault) -> T) -> Result<T, VaultError> {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let v = guard.as_mut().ok_or(VaultError::Locked)?;
        Ok(f(v))
    }

    /// 导出密文字节（同步广播用）
    pub fn export_bytes(&self) -> Result<Vec<u8>, VaultError> {
        self.with_ref(|v| v.export_bytes())?
    }

    /// 导入对端密文：本地主密码解不开则拒绝
    pub fn import_bytes(&self, bytes: &[u8]) -> Result<(), VaultError> {
        self.with_mut(|v| v.import_bytes(bytes))?
    }

    /// 保存到磁盘
    pub fn save(&self) -> Result<(), VaultError> {
        self.with_mut(|v| v.save())?
    }
}

/// 沿分组路径定位组 id（只读遍历；用 id 链避免迭代器活引用；空路径 = 根组）
fn find_group_id(db: &Database, path: &[String]) -> Option<keepass::db::GroupId> {
    if path.is_empty() {
        return Some(db.root().id());
    }
    let mut current: Option<keepass::db::GroupId> = None;
    for seg in path {
        let parent = match current {
            None => db.root(),
            Some(id) => db.group(id)?,
        };
        let next = parent.groups().find(|c| c.name == *seg)?;
        current = Some(next.id());
    }
    current
}

/// 递归收集条目（含嵌套分组）
fn collect_entries_rec(group: keepass::db::GroupRef<'_>, path: &[String], out: &mut Vec<EntryInfo>) {
    for e in group.entries() {
        out.push(EntryInfo {
            title: e.get_title().unwrap_or("").to_string(),
            username: e.get_username().unwrap_or("").to_string(),
            url: e.get_url().unwrap_or("").to_string(),
            group_path: path.to_vec(),
        });
    }
    for g in group.groups() {
        let mut p = path.to_vec();
        p.push(g.name.clone());
        collect_entries_rec(g, &p, out);
    }
}

impl Vault {
    /// 解锁已有库；文件不存在返回 Io 错误
    pub fn open(path: &Path, password: &str) -> Result<Self, VaultError> {
        let file = std::fs::File::open(path)?;
        let mut reader = std::io::BufReader::new(file);
        let db = Database::open(&mut reader, DatabaseKey::new().with_password(password))
            .map_err(|_| VaultError::WrongPassword)?;
        Ok(Self {
            path: path.to_path_buf(),
            db: Some(db),
            password: Some(password.to_string()),
        })
    }

    /// 新建库（主密码至少 4 位）；文件已存在则覆盖
    pub fn create(path: &Path, password: &str) -> Result<Self, VaultError> {
        if password.trim().len() < 4 {
            return Err(VaultError::Invalid("主密码至少 4 位".to_string()));
        }
        let db = Database::new();
        let mut v = Self {
            path: path.to_path_buf(),
            db: Some(db),
            password: Some(password.to_string()),
        };
        v.save()?;
        Ok(v)
    }

    /// 保险箱文件是否存在
    pub fn exists(path: &Path) -> bool {
        path.exists()
    }

    /// 锁定：清空内存中的解密库与主密码
    pub fn lock(&mut self) {
        self.db = None;
        self.password = None;
    }

    pub fn is_unlocked(&self) -> bool {
        self.db.is_some()
    }

    /// 保存到磁盘
    pub fn save(&mut self) -> Result<(), VaultError> {
        let db = self.db.as_ref().ok_or(VaultError::Locked)?;
        let pw = self.password.as_deref().ok_or(VaultError::Locked)?;
        let mut out = Vec::new();
        db.save(&mut out, DatabaseKey::new().with_password(pw))
            .map_err(|e| VaultError::Keepass(e.to_string()))?;
        std::fs::write(&self.path, &out)?;
        Ok(())
    }

    /// 导出密文字节（用于跨端同步；不落盘）
    pub fn export_bytes(&self) -> Result<Vec<u8>, VaultError> {
        let db = self.db.as_ref().ok_or(VaultError::Locked)?;
        let pw = self.password.as_deref().ok_or(VaultError::Locked)?;
        let mut out = Vec::new();
        db.save(&mut out, DatabaseKey::new().with_password(pw))
            .map_err(|e| VaultError::Keepass(e.to_string()))?;
        Ok(out)
    }

    /// 导入对端密文：必须能用本地主密码解开，否则拒绝（两端主密码需一致）
    pub fn import_bytes(&mut self, bytes: &[u8]) -> Result<(), VaultError> {
        let pw = self.password.as_deref().ok_or(VaultError::Locked)?;
        let mut cur = std::io::Cursor::new(bytes.to_vec());
        let db = Database::open(&mut cur, DatabaseKey::new().with_password(pw))
            .map_err(|_| VaultError::WrongPassword)?;
        self.db = Some(db);
        Ok(())
    }

    // ---------------- 分组 ----------------

    /// 列出根组下的直接子组
    pub fn list_groups(&self) -> Result<Vec<GroupInfo>, VaultError> {
        let db = self.db.as_ref().ok_or(VaultError::Locked)?;
        let mut out = Vec::new();
        for g in db.root().groups() {
            out.push(GroupInfo {
                name: g.name.clone(),
                path: vec![g.name.clone()],
                entry_count: g.entries().count(),
            });
        }
        Ok(out)
    }

    /// 新建子组（parent 为空则建在根组下）
    pub fn add_group(&mut self, parent: &[String], name: &str) -> Result<(), VaultError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(VaultError::Invalid("组名不能为空".to_string()));
        }
        let db = self.db.as_mut().ok_or(VaultError::Locked)?;
        let id = find_group_id(db, parent)
            .ok_or_else(|| VaultError::NotFound("父组不存在".to_string()))?;
        {
            let mut g = db.group_mut(id).expect("group_mut");
            g.add_group()
                .edit(|ng| ng.name = name.to_string());
        }
        Ok(())
    }

    // ---------------- 条目 ----------------

    /// 列出全部条目（含嵌套分组，不含密码）
    pub fn list_entries(&self) -> Result<Vec<EntryInfo>, VaultError> {
        let db = self.db.as_ref().ok_or(VaultError::Locked)?;
        let mut out = Vec::new();
        collect_entries_rec(db.root(), &[], &mut out);
        Ok(out)
    }

    /// 按组路径+标题定位条目 id
    fn entry_id(&self, group_path: &[String], title: &str) -> Result<keepass::db::EntryId, VaultError> {
        let db = self.db.as_ref().ok_or(VaultError::Locked)?;
        let gid = find_group_id(db, group_path)
            .ok_or_else(|| VaultError::NotFound("组不存在".to_string()))?;
        let g = db.group(gid).expect("group");
        let e = g
            .entry_by_name(title)
            .ok_or_else(|| VaultError::NotFound(format!("条目不存在: {}", title)))?;
        Ok(e.id())
    }

    /// 取条目完整字段（含密码）
    pub fn get_entry(&self, group_path: &[String], title: &str) -> Result<EntryFull, VaultError> {
        let db = self.db.as_ref().ok_or(VaultError::Locked)?;
        let gid = find_group_id(db, group_path)
            .ok_or_else(|| VaultError::NotFound("组不存在".to_string()))?;
        let g = db.group(gid).expect("group");
        let e = g
            .entry_by_name(title)
            .ok_or_else(|| VaultError::NotFound(format!("条目不存在: {}", title)))?;
        Ok(EntryFull {
            title: e.get_title().unwrap_or("").to_string(),
            username: e.get_username().unwrap_or("").to_string(),
            password: e.get_password().unwrap_or("").to_string(),
            url: e.get_url().unwrap_or("").to_string(),
            notes: e.get(fields::NOTES).unwrap_or("").to_string(),
            group_path: group_path.to_vec(),
        })
    }

    /// 只取密码（自动填充用）
    pub fn get_password(&self, group_path: &[String], title: &str) -> Result<String, VaultError> {
        let db = self.db.as_ref().ok_or(VaultError::Locked)?;
        let gid = find_group_id(db, group_path)
            .ok_or_else(|| VaultError::NotFound("组不存在".to_string()))?;
        let g = db.group(gid).expect("group");
        let e = g
            .entry_by_name(title)
            .ok_or_else(|| VaultError::NotFound(format!("条目不存在: {}", title)))?;
        e.get_password()
            .map(str::to_string)
            .ok_or_else(|| VaultError::NotFound("该条目无密码字段".to_string()))
    }

    /// 新增条目（同组同标题不可重复）
    pub fn add_entry(
        &mut self,
        group_path: &[String],
        title: &str,
        username: &str,
        password: &str,
        url: &str,
        notes: &str,
    ) -> Result<(), VaultError> {
        let title = title.trim();
        if title.is_empty() {
            return Err(VaultError::Invalid("标题不能为空".to_string()));
        }
        let db = self.db.as_mut().ok_or(VaultError::Locked)?;
        let gid = find_group_id(db, group_path)
            .ok_or_else(|| VaultError::NotFound("组不存在".to_string()))?;
        {
            let mut g = db.group_mut(gid).expect("group_mut");
            if g.as_ref().entry_by_name(title).is_some() {
                return Err(VaultError::Exists(format!("同名条目已存在: {}", title)));
            }
            let mut e = g.add_entry();
            e.set_unprotected(fields::TITLE, title);
            e.set_unprotected(fields::USERNAME, username);
            e.set_protected(fields::PASSWORD, password);
            e.set_unprotected(fields::URL, url);
            e.set_unprotected(fields::NOTES, notes);
        }
        Ok(())
    }

    /// 更新条目字段（标题不变，其余覆盖）
    pub fn update_entry(
        &mut self,
        group_path: &[String],
        title: &str,
        username: &str,
        password: &str,
        url: &str,
        notes: &str,
    ) -> Result<(), VaultError> {
        let eid = self.entry_id(group_path, title)?;
        let db = self.db.as_mut().ok_or(VaultError::Locked)?;
        let mut e = db.entry_mut(eid).expect("entry_mut");
        e.set_unprotected(fields::USERNAME, username);
        e.set_protected(fields::PASSWORD, password);
        e.set_unprotected(fields::URL, url);
        e.set_unprotected(fields::NOTES, notes);
        Ok(())
    }

    /// 删除条目
    pub fn delete_entry(&mut self, group_path: &[String], title: &str) -> Result<(), VaultError> {
        let eid = self.entry_id(group_path, title)?;
        let db = self.db.as_mut().ok_or(VaultError::Locked)?;
        let e = db
            .entry_mut(eid)
            .ok_or_else(|| VaultError::NotFound("条目不存在".to_string()))?;
        e.remove();
        Ok(())
    }

    /// 删除分组（连同其下条目；根组不可删）
    pub fn delete_group(&mut self, group_path: &[String]) -> Result<(), VaultError> {
        if group_path.is_empty() {
            return Err(VaultError::Invalid("根组不可删除".to_string()));
        }
        let db = self.db.as_mut().ok_or(VaultError::Locked)?;
        let gid = find_group_id(db, group_path)
            .ok_or_else(|| VaultError::NotFound("组不存在".to_string()))?;
        let g = db
            .group_mut(gid)
            .ok_or_else(|| VaultError::NotFound("组不存在".to_string()))?;
        g.remove();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tmp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("dada_vault_{}_{}.kdbx", name, std::process::id()))
    }

    #[test]
    fn vault_create_open_add_list() {
        let p = tmp_path("basic");
        let _ = std::fs::remove_file(&p);

        // 新建并添加条目/分组
        let mut v = Vault::create(&p, "主密码123").expect("create");
        v.add_entry(&[], "邮箱", "me@x.com", "pw123", "https://mail.x.com", "备注")
            .expect("add root entry");
        v.add_group(&[], "银行卡").expect("add group");
        v.add_entry(&["银行卡".to_string()], "招行", "user", "6222secret", "", "")
            .expect("add nested entry");
        v.save().expect("save");
        drop(v);

        // 重新打开验证
        let mut v2 = Vault::open(&p, "主密码123").expect("open");
        let entries = v2.list_entries().unwrap();
        assert_eq!(entries.len(), 2, "应有 2 个条目");
        let e = v2.get_entry(&["银行卡".to_string()], "招行").unwrap();
        assert_eq!(e.password, "6222secret");
        assert_eq!(e.username, "user");
        let root_e = v2.get_entry(&[], "邮箱").unwrap();
        assert_eq!(root_e.password, "pw123");
        assert_eq!(root_e.notes, "备注");

        // 错误密码打不开
        assert!(Vault::open(&p, "错密码").is_err());

        // 同名条目拒绝
        assert!(v2.add_entry(&[], "邮箱", "a", "b", "", "").is_err());

        // 锁定后不可访问
        v2.lock();
        assert!(!v2.is_unlocked());
        assert!(v2.list_entries().is_err());
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn vault_update_delete_export_import() {
        let p = tmp_path("upd");
        let _ = std::fs::remove_file(&p);
        let mut v = Vault::create(&p, "主密码123").unwrap();
        v.add_entry(&[], "网站", "u", "oldpw", "", "").unwrap();
        // 更新
        v.update_entry(&[], "网站", "u2", "newpw", "https://x", "note").unwrap();
        let e = v.get_entry(&[], "网站").unwrap();
        assert_eq!(e.password, "newpw");
        assert_eq!(e.username, "u2");
        // 导出密文
        let bytes = v.export_bytes().unwrap();
        assert!(!bytes.is_empty());
        // 删除
        v.delete_entry(&[], "网站").unwrap();
        assert!(v.list_entries().unwrap().is_empty());
        // 导入对端密文（同主密码）
        v.import_bytes(&bytes).unwrap();
        assert_eq!(v.list_entries().unwrap().len(), 1);
        assert_eq!(v.get_entry(&[], "网站").unwrap().password, "newpw");
        // 导入错误主密码的密文 → 拒绝
        let mut v3 = Vault::open(&p, "主密码123").unwrap();
        let other_p = tmp_path("other");
        let _ = std::fs::remove_file(&other_p);
        let mut other = Vault::create(&other_p, "另一个密码").unwrap();
        other.add_entry(&[], "x", "y", "z", "", "").unwrap();
        let other_bytes = other.export_bytes().unwrap();
        assert!(v3.import_bytes(&other_bytes).is_err(), "不同主密码的密文应拒绝");
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(&other_p);
    }

    #[test]
    fn vault_group_delete_and_weak_password() {
        let p = tmp_path("grp");
        let _ = std::fs::remove_file(&p);
        // 弱密码拒绝
        assert!(Vault::create(&p, "12").is_err());
        let mut v = Vault::create(&p, "主密码123").unwrap();
        v.add_group(&[], "A").unwrap();
        v.add_group(&["A".to_string()], "A1").unwrap();
        v.add_entry(&["A".to_string(), "A1".to_string()], "k", "v", "s", "", "").unwrap();
        // 删除子组（连带条目）
        v.delete_group(&["A".to_string(), "A1".to_string()]).unwrap();
        assert!(v.list_entries().unwrap().is_empty());
        // 删不存在的组
        assert!(v.delete_group(&["不存在".to_string()]).is_err());
        let _ = std::fs::remove_file(&p);
    }
}
