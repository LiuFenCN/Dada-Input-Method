//! kdbx4 读写冒烟测试：验证 keepass crate 可用（密码保险箱功能的存储基础）。
use keepass::db::fields;
use keepass::{Database, DatabaseKey};
use std::io::Cursor;

fn sample_db() -> Database {
    let mut db = Database::new();
    let mut root = db.root_mut();
    let mut e = root.add_entry();
    e.set_unprotected(fields::TITLE, "测试账号");
    e.set_unprotected(fields::USERNAME, "user@example.com");
    e.set_protected(fields::PASSWORD, "s3cret!");
    e.set_unprotected(fields::URL, "https://example.com");
    db
}

fn save_db(db: &Database, password: &str) -> Vec<u8> {
    let mut out = Vec::new();
    db.save(&mut out, DatabaseKey::new().with_password(password))
        .expect("kdbx4 写入失败");
    out
}

fn open_db(bytes: &[u8], password: &str) -> Database {
    let mut cur = Cursor::new(bytes.to_vec());
    Database::open(&mut cur, DatabaseKey::new().with_password(password))
        .expect("kdbx4 读取失败")
}

#[test]
fn kdbx4_write_read_smoke() {
    let db = sample_db();
    let out = save_db(&db, "主密码");
    assert!(!out.is_empty(), "kdbx 输出为空");

    let db2 = open_db(&out, "主密码");
    let root_ref = db2.root();
    let entries: Vec<_> = root_ref.entries().collect();
    assert_eq!(entries.len(), 1, "条目数应为 1");
    let got = &entries[0];
    assert_eq!(got.get_title().unwrap_or(""), "测试账号");
    assert_eq!(got.get_username().unwrap_or(""), "user@example.com");
    assert_eq!(got.get_password().unwrap_or(""), "s3cret!");
    assert_eq!(got.get_url().unwrap_or(""), "https://example.com");

    // 错误主密码必须打不开
    let mut cur2 = Cursor::new(out);
    assert!(
        Database::open(&mut cur2, DatabaseKey::new().with_password("错误密码")).is_err(),
        "错误主密码不应能打开"
    );
}

#[test]
fn kdbx4_nested_group() {
    let mut db = Database::new();
    let mut root = db.root_mut();
    let mut g = root.add_group();
    g.name = "银行卡".into();
    let mut e = g.add_entry();
    e.set_unprotected(fields::TITLE, "招行卡");
    e.set_protected(fields::PASSWORD, "123456");

    let out = save_db(&db, "主密码");
    let db2 = open_db(&out, "主密码");
    let root_ref = db2.root();
    let groups: Vec<_> = root_ref.groups().collect();
    assert_eq!(groups.len(), 1, "子组数应为 1");
    assert_eq!(groups[0].name, "银行卡");
    let entries: Vec<_> = groups[0].entries().collect();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].get_title().unwrap_or(""), "招行卡");
    assert_eq!(entries[0].get_password().unwrap_or(""), "123456");
}

#[test]
fn kdbx4_group_by_path_and_search() {
    let mut db = Database::new();
    let mut root = db.root_mut();
    let mut g = root.add_group();
    g.name = "社交".into();
    let mut e = g.add_entry();
    e.set_unprotected(fields::TITLE, "微信");
    e.set_protected(fields::PASSWORD, "wx-secret");
    e.set_unprotected(fields::URL, "weixin://");

    let out = save_db(&db, "主密码");
    let db2 = open_db(&out, "主密码");
    // 按路径找组
    let root_ref = db2.root();
    let path = ["社交"];
    let g2 = root_ref.group_by_path(&path).expect("按路径找组失败");
    assert_eq!(g2.name, "社交");
    // 按标题找条目
    let e2 = g2.entry_by_name("微信").expect("按标题找条目失败");
    assert_eq!(e2.get_password().unwrap_or(""), "wx-secret");
}

#[test]
fn kdbx4_roundtrip_many_entries() {
    let mut db = Database::new();
    let mut root = db.root_mut();
    for i in 0..50 {
        let mut e = root.add_entry();
        e.set_unprotected(fields::TITLE, format!("条目{}", i));
        e.set_protected(fields::PASSWORD, format!("pw{}", i));
    }
    let out = save_db(&db, "主密码");
    let db2 = open_db(&out, "主密码");
    assert_eq!(db2.num_entries(), 50);
    let root_ref = db2.root();
    let titles: Vec<String> = root_ref
        .entries()
        .map(|e| e.get_title().unwrap_or("").to_string())
        .collect();
    assert!(titles.contains(&"条目0".to_string()));
    assert!(titles.contains(&"条目49".to_string()));
}
