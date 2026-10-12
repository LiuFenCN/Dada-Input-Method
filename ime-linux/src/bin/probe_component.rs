//! 探针：向 IBus daemon 请求 org.freedesktop.IBus.Component 的 introspection。
//!
//! 目的：**不凭记忆写接口签名**。Component 接口的方法名/签名在 zbus 侧需要精确
//! 匹配，写错一个参数类型引擎就注册不上（且报错难懂）。直接问 daemon 要一份
//! introspection XML —— 唯一权威来源。
//!
//! 用法（需 IBus 图形会话，或临时 `dbus-run-session`）：
//!   `cargo run --release -p ime-linux --bin probe_component`

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::OwnedObjectPath;

const IBUS: &str = "org.freedesktop.IBus";
const COMPONENT: &str = "/org/freedesktop/IBus/Component";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let conn = Connection::session()?;
    println!(
        "[probe] bus 已连接: {:?}",
        conn.unique_name().map(|n| n.to_string())
    );

    // zbus 4 的 blocking Proxy 用 `.introspect()` 拉接口 XML。
    let proxy = Proxy::new(&conn, IBUS, COMPONENT, "org.freedesktop.IBus.Component")?;
    match proxy.introspect() {
        Ok(xml) => {
            let xml = xml.to_string();
            println!("[probe] === Component introspection ({} 字节) ===", xml.len());
            for line in xml.lines() {
                let t = line.trim();
                if t.starts_with("<interface")
                    || t.starts_with("<method")
                    || t.starts_with("<signal")
                    || t.starts_with("<property")
                    || t.contains("<arg")
                {
                    println!("  {}", t.replace("<'", "<'").trim());
                }
            }
        }
        Err(e) => println!("[probe] introspect 失败: {e}"),
    }

    // 直接调 CreateInputContext 验签名（能通说明方法名 + 参数正确）
    match proxy.call::<_, _, OwnedObjectPath>("CreateInputContext", &("dada-probe",)) {
        Ok(path) => println!("[probe] CreateInputContext OK -> {path}"),
        Err(e) => println!("[probe] CreateInputContext 失败: {e}"),
    }

    Ok(())
}