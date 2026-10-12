//! IBus 引擎 —— 临时探针：确认 zbus 4 的 API 与 IBus 注册流程可用。
//!
//! 只做两件事：
//! 1. 连上 session bus，调 `org.freedesktop.DBus.Hello` 拿唯一名；
//! 2. 列出 bus 上现有的 `org.freedesktop.IBus` 相关名字，确认守护进程在位。
//!
//! 用法：`dbus-run-session -- cargo run --release -p ime-linux --bin probe_ibus`

use zbus::blocking::{Connection, Proxy};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let conn = Connection::session()?;
    println!("[probe] 已连接 session bus");

    // ⚠️ 不要手动调 `org.freedesktop.DBus.Hello` —— zbus 4 在建立连接时**已经自动调过**，
    // 再调一次会得到 `Error.Failed: "Already handled an Hello message"`。直接问连接要唯一名。
    let unique = conn
        .unique_name()
        .map(|n| n.to_string())
        .unwrap_or_else(|| "<unknown>".to_string());
    println!("[probe] unique name = {unique}");

    let dbus = Proxy::new(
        &conn,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
    )?;
    let names: Vec<String> = dbus.call("ListNames", &())?;
    println!("[probe] bus 上共 {} 个名字", names.len());
    for n in &names {
        if n.contains("IBus") || n.contains("ibus") {
            println!("[probe]   {n}");
        }
    }

    // IBus 守护进程是否在位：Hello 一个已知的 well-known name
    let ibus = Proxy::new(
        &conn,
        "org.freedesktop.IBus",
        "/org/freedesktop/IBus",
        "org.freedesktop.IBus",
    )?;
    match ibus.call::<_, _, String>("GetVersion", &()) {
        Ok(v) => println!("[probe] IBus 守护进程在线，GetVersion -> {v}"),
        Err(e) => println!("[probe] IBus 守护进程不可用（{e}）——用 dbus-run-session 起临时会话即可"),
    }

    Ok(())
}