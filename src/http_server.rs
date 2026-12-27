//! HTTP API 服务器
//! 提供 AI 重排、配置读写等 HTTP 接口
//!
//! 端点：
//!   POST /rerank    —— 候选词重排，返回排列映射
//!   POST /learn     —— 记录用户选词（学习）
//!   GET  /config    —— 读取当前 RIME 配置
//!   POST /config    —— 写入配置 patch 并可选触发重新部署
//!   POST /deploy    —— 单独触发重新部署
//!   GET  /health    —— 健康检查

use crate::ai::{AiRerankRequest, AiService};
use crate::config_api::ConfigService;
use crate::sync::SyncService;
use crate::vault::VaultService;
use serde::Deserialize;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// 启动 HTTP 服务器
pub async fn run_http_server(
    ai_service: Arc<dyn AiService>,
    config_service: Arc<ConfigService>,
    sync_service: Arc<SyncService>,
    vault_service: Arc<VaultService>,
    port: u16,
) -> Result<(), String> {
    // 绑定 0.0.0.0：允许局域网其他设备（手机等）访问 /sync/* 同步端点；
    // 非本机来源只能访问 /sync/*，其余设置/AI 端点受 handle_request 来源保护限制为本机。
    let addr = format!("0.0.0.0:{}", port);
    let listener = TcpListener::bind(&addr)
        .await
        .map_err(|e| format!("Failed to bind {}: {}", addr, e))?;

    log::info!("HTTP server listening on http://{}", addr);

    loop {
        match listener.accept().await {
            Ok((stream, addr)) => {
                let svc = ai_service.clone();
                let cfg = config_service.clone();
                let sync = sync_service.clone();
                let vault = vault_service.clone();
                let src_ip = addr.ip().to_string();
                tokio::spawn(async move {
                    if let Err(e) = handle_connection(stream, svc, cfg, sync, vault, src_ip).await {
                        log::error!("HTTP connection error: {}", e);
                    }
                });
            }
            Err(e) => {
                log::warn!("HTTP accept error: {}", e);
            }
        }
    }
}

async fn handle_connection(
    mut stream: tokio::net::TcpStream,
    ai_service: Arc<dyn AiService>,
    config_service: Arc<ConfigService>,
    sync_service: Arc<SyncService>,
    vault_service: Arc<VaultService>,
    src_ip: String,
) -> Result<(), String> {
    let mut buf = vec![0u8; 8192];
    let mut total = Vec::new();

    loop {
        let n = stream
            .read(&mut buf)
            .await
            .map_err(|e| format!("read: {}", e))?;
        if n == 0 {
            break;
        }
        total.extend_from_slice(&buf[..n]);
        if let Some(header_end) = find_header_end(&total) {
            let header_str = String::from_utf8_lossy(&total[..header_end]);
            let content_length = parse_content_length(&header_str);
            let body_start = header_end + 4;
            let body_have = total.len().saturating_sub(body_start);
            if body_have >= content_length {
                let body = if content_length > 0 {
                    total[body_start..body_start + content_length].to_vec()
                } else {
                    Vec::new()
                };
                let (status, content_type, body_out) = handle_request(
                    &header_str,
                    &body,
                    &ai_service,
                    &config_service,
                    &sync_service,
                    &vault_service,
                    &src_ip,
                )
                .await;
                let resp = build_response(status, content_type, &body_out);
                stream
                    .write_all(resp.as_bytes())
                    .await
                    .map_err(|e| format!("write: {}", e))?;
                return Ok(());
            }
        }
        if total.len() > 20 * 1024 * 1024 {
            let resp = build_response("413 Payload Too Large", "text/plain", b"too large");
            let _ = stream.write_all(resp.as_bytes()).await;
            return Ok(());
        }
    }
    Ok(())
}

fn find_header_end(data: &[u8]) -> Option<usize> {
    data.windows(4).position(|w| w == b"\r\n\r\n")
}

fn parse_content_length(header: &str) -> usize {
    for line in header.lines() {
        if let Some(v) = line.strip_prefix("Content-Length:") {
            return v.trim().parse().unwrap_or(0);
        }
        if let Some(v) = line.strip_prefix("content-length:") {
            return v.trim().parse().unwrap_or(0);
        }
    }
    0
}

/// Origin 头是否来自本机（无 Origin 视为合法：curl / 原生客户端 / 设置程序代理都不带）。
fn origin_is_local(header: &str) -> bool {
    let origin = header.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        if k.trim().eq_ignore_ascii_case("origin") {
            Some(v.trim())
        } else {
            None
        }
    });
    let Some(o) = origin else {
        return true;
    };
    // "null" 来自 file:// 页面或沙箱 iframe，一律不认。
    if o.eq_ignore_ascii_case("null") {
        return false;
    }
    // 形如 http://127.0.0.1:13210、https://localhost、http://[::1]:8080
    let host = o
        .split("://")
        .nth(1)
        .unwrap_or("")
        .split(['/', '?'])
        .next()
        .unwrap_or("");
    let host_only = if host.starts_with('[') {
        // IPv6 字面量带端口：[::1]:8080 → [::1]
        host.split(']').next().map(|h| format!("{h}]")).unwrap_or_default()
    } else {
        host.split(':').next().unwrap_or("").to_string()
    };
    matches!(host_only.as_str(), "127.0.0.1" | "localhost" | "[::1]")
}

async fn handle_request(
    header: &str,
    body: &[u8],
    ai_service: &Arc<dyn AiService>,
    config_service: &Arc<ConfigService>,
    sync_service: &Arc<SyncService>,
    vault_service: &Arc<VaultService>,
    src_ip: &str,
) -> (&'static str, &'static str, Vec<u8>) {
    let mut lines = header.lines();
    let request_line = match lines.next() {
        Some(l) => l,
        None => return ("400 Bad Request", "text/plain", b"bad request".to_vec()),
    };
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");

    // 解析路径（去掉 query string）
    let path = path.split('?').next().unwrap_or(path);

    // 跨站防护（必须先于下面所有端点判断）：
    // 本服务绑 0.0.0.0 且响应带 `Access-Control-Allow-Origin: *`，于是**任意网页**都能
    // 从用户浏览器读本地接口（含 /vault/entries 明文密码、/config 配置）。
    // 关键点：浏览器访问 127.0.0.1 时 src_ip 也是 127.0.0.1，光靠 is_local 挡不住，
    // 只能看 Origin 头 —— 浏览器发起跨源请求一定带它，原生调用方（curl / 设置程序代理 /
    // Linux 面板 / 安卓 JNI）都不带，因此不会误伤。
    if !origin_is_local(header) {
        log::warn!("[HTTP] 拒绝跨源请求: path={}", path);
        return (
            "403 Forbidden",
            "text/plain",
            b"forbidden: cross-origin".to_vec(),
        );
    }

    // 局域网访问保护：非本机来源仅允许 /sync/* 同步端点（配对/剪贴板/负载/AI数据），
    // 其余设置/AI 端点只对本机(127.0.0.1)开放，避免局域网内被随意调用。
    let is_local = src_ip == "127.0.0.1" || src_ip == "::1" || src_ip.starts_with("127.");
    if !is_local && !path.starts_with("/sync/") {
        return ("403 Forbidden", "text/plain", b"forbidden: local only".to_vec());
    }
    // 蓝牙隧道把连接落到 127.0.0.1，对端真实身份由发起方在请求头里声明自己的蓝牙地址。
    // 只信任本机隧道来源，避免公网/局域网伪造。
    let bt_peer_addr: Option<String> = if is_local {
        header.lines().skip(1).find_map(|line| {
            let (k, v) = line.split_once(':')?;
            if k.trim().eq_ignore_ascii_case(crate::bt_rfcomm::BT_ADDR_HEADER) {
                crate::bt_rfcomm::mac_addr_string(v.trim())
            } else {
                None
            }
        }).or_else(|| {
            if path == "/sync/pair" || path == "/sync/pair_response" {
                crate::bt_rfcomm::take_incoming_peer()
                    .and_then(|m| crate::bt_rfcomm::mac_addr_string(&m))
            } else {
                None
            }
        })
    } else {
        None
    };

    // 密码保险箱端点（仅本机；密文走 /sync/payload 同步）
    if path.starts_with("/vault/") {
        if !is_local {
            return ("403 Forbidden", "text/plain", b"forbidden: local only".to_vec());
        }
        return handle_vault_request(method, path, body, vault_service, sync_service).await;
    }

    match (method, path) {
        // CORS 预检请求：所有端点都允许跨域 POST/GET + Content-Type 头
        ("OPTIONS", _) => {
            ("200 OK", "text/plain", Vec::new())
        }
        ("POST", "/clipboard/sensitive") => {
            let v: serde_json::Value = match serde_json::from_slice(body) {
                Ok(v) => v,
                Err(e) => return ("400 Bad Request", "application/json", format!(r#"{{"error":"invalid json: {}"}}"#, e).into_bytes()),
            };
            let text = v.get("text").and_then(|x| x.as_str()).unwrap_or_default();
            if text.is_empty() {
                return ("400 Bad Request", "application/json", br#"{"error":"text is empty"}"#.to_vec());
            }
            #[cfg(windows)]
            {
                if crate::clipboard_sec::set_sensitive_clipboard_text(text) {
                    ("200 OK", "application/json", br#"{"ok":true,"auto_clear_seconds":45}"#.to_vec())
                } else {
                    ("409 Conflict", "application/json", r#"{"error":"剪贴板被其他程序占用，请稍后再试"}"#.as_bytes().to_vec())
                }
            }
            #[cfg(not(windows))]
            {
                let _ = text;
                ("501 Not Implemented", "application/json", r#"{"error":"仅支持 Windows"}"#.as_bytes().to_vec())
            }
        }
        ("POST", "/clipboard/clear") => {
            #[cfg(windows)]
            crate::clipboard_sec::clear_sensitive_clipboard();
            ("200 OK", "application/json", br#"{"ok":true}"#.to_vec())
        }
        ("POST", "/rerank") => {
            let req: AiRerankRequest = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => {
                    let msg = format!(r#"{{"error":"invalid json: {}"}}"#, e);
                    return ("400 Bad Request", "application/json", msg.into_bytes());
                }
            };
            log::info!("[RERANK] input={}, candidates={}, context={:?}", req.input, req.candidates.len(), req.context);
            match ai_service.rerank(&req) {
                Ok(resp) => {
                    log::info!("[RERANK] ok: order={:?}, scores={:?}", resp.order, resp.scores);
                    let json = serde_json::to_vec(&resp).unwrap_or_else(|_| b"{}".to_vec());
                    ("200 OK", "application/json", json)
                }
                Err(e) => {
                    log::warn!("[RERANK] error: {}", e);
                    let msg = format!(r#"{{"error":"{}"}}"#, e.replace('"', "'"));
                    ("500 Internal Server Error", "application/json", msg.into_bytes())
                }
            }
        }
        ("POST", "/learn") => {
            let req: LearnRequest = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => {
                    let msg = format!(r#"{{"error":"invalid json: {}"}}"#, e);
                    return ("400 Bad Request", "application/json", msg.into_bytes());
                }
            };
            ai_service.learn(&req.context, &req.selected);
            log::info!("[LEARN] context={:?}, selected={}", req.context, req.selected);
            ("200 OK", "application/json", br#"{"learned":true}"#.to_vec())
        }
        ("GET", "/config") => match config_service.read_all() {
            Ok(v) => {
                let json = serde_json::to_vec(&v).unwrap_or_else(|_| b"{}".to_vec());
                ("200 OK", "application/json", json)
            }
            Err(e) => {
                let msg = format!(r#"{{"error":"{}"}}"#, e.replace('"', "'"));
                ("500 Internal Server Error", "application/json", msg.into_bytes())
            }
        },
        ("POST", "/config") => {
            let req: ConfigWriteRequest = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => {
                    let msg = format!(r#"{{"error":"invalid json: {}"}}"#, e);
                    return ("400 Bad Request", "application/json", msg.into_bytes());
                }
            };
            match config_service.write_patch(&req.file, req.patch, req.deploy) {
                Ok(()) => (
                    "200 OK",
                    "application/json",
                    br#"{"ok":true}"#.to_vec(),
                ),
                Err(e) => {
                    let msg = format!(r#"{{"error":"{}"}}"#, e.replace('"', "'"));
                    ("500 Internal Server Error", "application/json", msg.into_bytes())
                }
            }
        }
        ("POST", "/deploy") => match config_service.deploy() {
            Ok(()) => (
                "200 OK",
                "application/json",
                br#"{"deploying":true}"#.to_vec(),
            ),
            Err(e) => {
                let msg = format!(r#"{{"error":"{}"}}"#, e.replace('"', "'"));
                ("500 Internal Server Error", "application/json", msg.into_bytes())
            }
        },
        ("GET", "/health") => (
            "200 OK",
            "application/json",
            br#"{"status":"ok"}"#.to_vec(),
        ),
        // === 同步端点 ===
        ("GET", "/sync/devices") => {
            let devices = sync_service.get_devices();
            let json = serde_json::to_vec(&devices).unwrap_or_else(|_| b"[]".to_vec());
            ("200 OK", "application/json", json)
        }
        ("POST", "/sync/clipboard") => {
            let req: serde_json::Value = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => {
                    let msg = format!(r#"{{"error":"invalid json: {}"}}"#, e);
                    return ("400 Bad Request", "application/json", msg.into_bytes());
                }
            };
            let text = req.get("text").and_then(|v| v.as_str()).unwrap_or("");
            let timestamp = req.get("timestamp").and_then(|v| v.as_u64()).unwrap_or(0);
            let device_id = req.get("device_id").and_then(|v| v.as_str()).unwrap_or("");
            sync_service.note_peer_endpoint(device_id, src_ip, None);
            let msg = crate::sync::SyncMessage::ClipboardSync {
                text: text.to_string(),
                timestamp,
                device_id: device_id.to_string(),
            };
            let _ = sync_service.handle_sync_message(msg);
            log::info!("[SYNC] 剪贴板接收: {} chars from {}", text.len(), device_id);
            ("200 OK", "application/json", br#"{"ok":true}"#.to_vec())
        }
        ("POST", "/sync/ai_stats") => {
            let req: serde_json::Value = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => {
                    let msg = format!(r#"{{"error":"invalid json: {}"}}"#, e);
                    return ("400 Bad Request", "application/json", msg.into_bytes());
                }
            };
            let device_id = req.get("device_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let word_freq: std::collections::HashMap<String, u32> = req
                .get("word_freq")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let bigram_freq: std::collections::HashMap<String, std::collections::HashMap<String, u32>> = req
                .get("bigram_freq")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let is_master = req.get("is_master").and_then(|v| v.as_bool()).unwrap_or(false);
            let msg = crate::sync::SyncMessage::AiStatsSync {
                word_freq,
                bigram_freq,
                device_id,
                is_master,
            };
            let _ = sync_service.handle_sync_message(msg);
            log::info!("[SYNC] AI 学习数据接收");
            ("200 OK", "application/json", br#"{"ok":true}"#.to_vec())
        }
        ("POST", "/sync/user_dict") => {
            let req: crate::sync::UserDictSyncReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => {
                    let msg = format!(r#"{{"error":"invalid json: {}"}}"#, e);
                    return ("400 Bad Request", "application/json", msg.into_bytes());
                }
            };
            // 只接受已配对设备（与剪贴板/AI 数据一致），拒绝未配对设备的词库推送
            if !req.device_id.is_empty() && !sync_service.is_paired(&req.device_id) {
                log::warn!("[SYNC] 忽略未配对设备的词库同步: {}", req.device_id);
                return ("403 Forbidden", "application/json", br#"{"error":"not paired"}"#.to_vec());
            }
            let peer_port = req.port;
            sync_service.note_peer_endpoint(&req.device_id, src_ip, Some(peer_port));
            let received = sync_service.receive_user_dict(req.entries, req.hash);
            let out = serde_json::json!({"ok":true,"received":received});
            ("200 OK", "application/json", serde_json::to_vec(&out).unwrap_or_default())
        }
        ("GET", "/sync/status") => {
            let devices = sync_service.get_devices();
            let paired = sync_service.get_paired();
            let json = serde_json::json!({
                "device_id": sync_service.device_id(),
                "device_name": sync_service.device_name(),
                "ws_port": sync_service.ws_port(),
                "http_port": sync_service.http_port(),
                "is_master": sync_service.is_master(),
                "in_pairing_mode": sync_service.in_pairing_mode(),
                "my_pairing_code": sync_service.my_pairing_code(),
                "discovered_devices": devices.len(),
                "devices": devices,
                "paired": paired,
                "pending_requests": sync_service.get_pending_requests(),
                "last_pair_result": sync_service.take_pair_result(),
                "last_user_dict_sync_at": sync_service.last_user_dict_sync_at(),
            });
            let json = serde_json::to_vec(&json).unwrap_or_else(|_| b"{}".to_vec());
            ("200 OK", "application/json", json)
        }
        // === 跨端互联管理端点 ===
        // 收到对端配对请求：校验口令后挂起为待确认请求（蓝牙式），返回 status=pending
        ("POST", "/sync/pair") => {
            let req: serde_json::Value = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(_) => return ("400 Bad Request", "application/json", br#"{"error":"invalid json"}"#.to_vec()),
            };
            let code = req.get("code").and_then(|v| v.as_str()).unwrap_or("");
            let peer_id = req.get("device_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if peer_id.is_empty() {
                return ("400 Bad Request", "application/json", br#"{"error":"missing device_id"}"#.to_vec());
            }
            let peer = crate::sync::PairedDevice {
                device_id: peer_id.clone(),
                device_name: req.get("device_name").and_then(|v| v.as_str()).unwrap_or("Unknown").to_string(),
                device_type: match req.get("device_type").and_then(|v| v.as_str()).unwrap_or("") {
                    "Windows" => crate::sync::DeviceType::Windows,
                    "Android" => crate::sync::DeviceType::Android,
                    _ => crate::sync::DeviceType::Other,
                },
                addr: bt_peer_addr.clone().unwrap_or_else(|| src_ip.to_string()),
                port: req.get("port").and_then(|v| v.as_u64()).unwrap_or(9877) as u16,
                is_master: req.get("is_master").and_then(|v| v.as_bool()).unwrap_or(false),
                paired_at: crate::sync::now_secs(),
                pairing_code: code.to_string(),
            };
            if sync_service.handle_pair_request(code, peer).is_some() {
                // 请求已挂起，等待本机用户确认；告知发起方等待
                let json = serde_json::json!({
                    "status": "pending",
                    "device_id": sync_service.device_id(),
                    "device_name": sync_service.device_name(),
                    "device_type": sync_service.device_type().to_string(),
                    "port": sync_service.http_port(),
                    "is_master": sync_service.is_master(),
                });
                let json = serde_json::to_vec(&json).unwrap_or_else(|_| br#"{"status":"pending"}"#.to_vec());
                ("200 OK", "application/json", json)
            } else {
                ("403 Forbidden", "application/json", br#"{"error":"pairing code mismatch"}"#.to_vec())
            }
        }
        // 本机用户接受配对请求（设置页调用）：加入已配对 + 向发起方回传 accepted=true
        ("POST", "/sync/pair_accept") => {
            let req: serde_json::Value = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(_) => return ("400 Bad Request", "application/json", br#"{"error":"invalid json"}"#.to_vec()),
            };
            let device_id = req.get("device_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let found = sync_service.get_pending_requests().into_iter().find(|p| p.device_id == device_id);
            match found {
                Some(pr) => {
                    let ok = sync_service.accept_pair_local(&pr);
                    let sync2 = sync_service.clone();
                    tokio::spawn(async move {
                        let _ = sync2.send_pair_response(&pr, true).await;
                    });
                    let json = serde_json::json!({"ok": ok, "paired": true});
                    ("200 OK", "application/json", serde_json::to_vec(&json).unwrap_or_default())
                }
                None => ("404 Not Found", "application/json", br#"{"ok":false,"error":"no pending request"}"#.to_vec()),
            }
        }
        // 本机用户拒绝配对请求（设置页调用）：向发起方回传 accepted=false
        ("POST", "/sync/pair_reject") => {
            let req: serde_json::Value = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(_) => return ("400 Bad Request", "application/json", br#"{"error":"invalid json"}"#.to_vec()),
            };
            let device_id = req.get("device_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let found = sync_service.get_pending_requests().into_iter().find(|p| p.device_id == device_id);
            match found {
                Some(pr) => {
                    let _ = sync_service.reject_pair_local(&pr);
                    let sync2 = sync_service.clone();
                    tokio::spawn(async move {
                        let _ = sync2.send_pair_response(&pr, false).await;
                    });
                    ("200 OK", "application/json", br#"{"ok":true,"paired":false}"#.to_vec())
                }
                None => ("404 Not Found", "application/json", br#"{"ok":false,"error":"no pending request"}"#.to_vec()),
            }
        }
        // 对端回传配对结果（被配对方接受/拒绝后调用，发起方据此完成/终止配对）
        ("POST", "/sync/pair_response") => {
            let req: serde_json::Value = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(_) => return ("400 Bad Request", "application/json", br#"{"error":"invalid json"}"#.to_vec()),
            };
            let device_id = req.get("device_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let device_name = req.get("device_name").and_then(|v| v.as_str()).unwrap_or("Unknown").to_string();
            let device_type = match req.get("device_type").and_then(|v| v.as_str()).unwrap_or("") {
                "Windows" => crate::sync::DeviceType::Windows,
                "Android" => crate::sync::DeviceType::Android,
                _ => crate::sync::DeviceType::Other,
            };
            let port = req.get("port").and_then(|v| v.as_u64()).unwrap_or(9877) as u16;
            let is_master = req.get("is_master").and_then(|v| v.as_bool()).unwrap_or(false);
            let accepted = req.get("accepted").and_then(|v| v.as_bool()).unwrap_or(false);
            // 【哒哒输入法】对端回传配对结果时带配对码，保存后不再显示「旧版配对」
            let pair_code = req.get("code").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let peer_addr = bt_peer_addr.clone().unwrap_or_else(|| src_ip.to_string());
            sync_service.handle_pair_response(&device_id, &device_name, device_type, &peer_addr, port, is_master, &pair_code, accepted);
            ("200 OK", "application/json", br#"{"ok":true}"#.to_vec())
        }
        // 进入/退出配对模式（设置页调用）
        ("POST", "/sync/pair_request") => {
            let req: serde_json::Value = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(_) => return ("400 Bad Request", "application/json", br#"{"error":"invalid json"}"#.to_vec()),
            };
            let code = req.get("code").and_then(|v| v.as_str()).unwrap_or("");
            let ok = sync_service.enter_pairing(code);
            let json = serde_json::json!({"ok": ok, "in_pairing_mode": sync_service.in_pairing_mode()});
            let json = serde_json::to_vec(&json).unwrap_or_default();
            if ok {
                ("200 OK", "application/json", json)
            } else {
                ("400 Bad Request", "application/json", json)
            }
        }
        // 用本机自动生成的配对码进入配对模式（一键配对，无需手动输入）
        ("POST", "/sync/pair_with_own") => {
            let ok = sync_service.enter_pairing_with_own();
            let json = serde_json::json!({
                "ok": ok,
                "my_pairing_code": sync_service.my_pairing_code(),
                "in_pairing_mode": sync_service.in_pairing_mode(),
            });
            let json = serde_json::to_vec(&json).unwrap_or_default();
            if ok {
                ("200 OK", "application/json", json)
            } else {
                ("400 Bad Request", "application/json", json)
            }
        }
        // 重新生成本机配对码
        ("POST", "/sync/reset_pairing_code") => {
            let code = sync_service.reset_my_pairing_code();
            let json = serde_json::json!({"my_pairing_code": code});
            let json = serde_json::to_vec(&json).unwrap_or_default();
            ("200 OK", "application/json", json)
        }
        // 与所有已发现设备发起配对（双方口令一致）
        ("POST", "/sync/pair_all") => {
            let count = sync_service.pair_with_all_discovered().await;
            let json = serde_json::json!({"paired": count});
            let json = serde_json::to_vec(&json).unwrap_or_default();
            ("200 OK", "application/json", json)
        }
        // 向指定已发现设备发起配对（蓝牙式：目标端校验口令并挂起请求，等对方用户确认）
        ("POST", "/sync/pair_to") => {
            let req: serde_json::Value = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(_) => return ("400 Bad Request", "application/json", br#"{"error":"invalid json"}"#.to_vec()),
            };
            let addr = req.get("addr").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let port = req.get("port").and_then(|v| v.as_u64()).unwrap_or(9877) as u16;
            let code = req.get("code").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if addr.is_empty() || code.is_empty() {
                return ("400 Bad Request", "application/json", br#"{"error":"missing addr/code"}"#.to_vec());
            }
            let outcome = sync_service.pair_to(&addr, port, &code).await;
            let outcome_str = match outcome {
                crate::sync::PairOutcome::Pending => "pending",
                crate::sync::PairOutcome::Paired => "paired",
                crate::sync::PairOutcome::Rejected => "rejected",
            };
            let json = serde_json::json!({"outcome": outcome_str});
            ("200 OK", "application/json", serde_json::to_vec(&json).unwrap_or_default())
        }
        // 设置主设备标志
        ("POST", "/sync/set_master") => {
            let req: serde_json::Value = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(_) => return ("400 Bad Request", "application/json", br#"{"error":"invalid json"}"#.to_vec()),
            };
            let master = req.get("master").and_then(|v| v.as_bool()).unwrap_or(false);
            sync_service.set_master(master);
            ("200 OK", "application/json", br#"{"ok":true}"#.to_vec())
        }
        // 修改设备名
        ("POST", "/sync/set_name") => {
            let req: serde_json::Value = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(_) => return ("400 Bad Request", "application/json", br#"{"error":"invalid json"}"#.to_vec()),
            };
            let name = req.get("name").and_then(|v| v.as_str()).unwrap_or("");
            sync_service.set_device_name(name);
            ("200 OK", "application/json", br#"{"ok":true}"#.to_vec())
        }
        // 移除已配对设备（取消配对）。
        // 本机主动移除时（无 peer_triggered）：移除后向对端通知，让其同步移除本机；
        // 对端收到 peer_triggered=true 时：仅移除本机存储的对端记录，不再回发（避免循环）。
        ("POST", "/sync/remove_paired") => {
            let req: serde_json::Value = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(_) => return ("400 Bad Request", "application/json", br#"{"error":"invalid json"}"#.to_vec()),
            };
            let device_id = req.get("device_id").and_then(|v| v.as_str()).unwrap_or("");
            let peer_triggered = req.get("peer_triggered").and_then(|v| v.as_bool()).unwrap_or(false);
            if peer_triggered {
                let removed = sync_service.remove_paired(device_id);
                let json = serde_json::json!({"ok": removed});
                return ("200 OK", "application/json", serde_json::to_vec(&json).unwrap_or_default());
            }
            // 本机主动移除：先取被移除设备信息（用于通知对端），再移除本地
            let removed_peer = sync_service
                .get_paired()
                .into_iter()
                .find(|p| p.device_id == device_id);
            let removed = sync_service.remove_paired_with_info(device_id);
            if let Some(peer) = removed_peer {
                let sync2 = sync_service.clone();
                tokio::spawn(async move {
                    sync2.notify_unpaired(&peer).await;
                });
            }
            let json = serde_json::json!({"ok": removed});
            let json = serde_json::to_vec(&json).unwrap_or_default();
            ("200 OK", "application/json", json)
        }
        // 接收图片/文件负载（JSON + base64）
        ("POST", "/sync/payload") => {
            let req: serde_json::Value = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(_) => return ("400 Bad Request", "application/json", br#"{"error":"invalid json"}"#.to_vec()),
            };
            let kind = req.get("kind").and_then(|v| v.as_str()).unwrap_or("file").to_string();
            let name = req.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let mime = req.get("mime").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let device_id = req.get("device_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let data_b64 = req.get("data_b64").and_then(|v| v.as_str()).unwrap_or("");
            let data = crate::sync::base64_decode(data_b64);
            if data.is_empty() {
                return ("400 Bad Request", "application/json", br#"{"error":"empty payload"}"#.to_vec());
            }
            sync_service.note_peer_endpoint(&device_id, src_ip, None);
            sync_service.receive_payload(&kind, &name, &mime, data, &device_id);
            ("200 OK", "application/json", br#"{"ok":true}"#.to_vec())
        }
        // === 设置面板静态文件服务 ===
        // /settings/ → {exe_dir}/settings/index.html
        // /settings/assets/xxx.js → {exe_dir}/settings/assets/xxx.js
        // 解决 file:// 协议下 ES module CORS 失败导致白屏的问题
        _ if path.starts_with("/settings") => serve_static_file(path),
        ("GET", "/") => (
            "200 OK",
            "application/json",
            br#"{"service":"dadashurufa-ime-core","endpoints":["POST /rerank","POST /learn","GET /config","POST /config","POST /deploy","GET /health","GET /settings/"]}"#
                .to_vec(),
        ),
        _ => ("404 Not Found", "text/plain", b"not found".to_vec()),
    }
}

// ==================== 密码保险箱端点（/vault/*，仅本机） ====================

#[derive(Deserialize)]
struct VaultPasswordReq {
    password: String,
}

/// DAA 联动请求：目标 DAA 库路径 + 该库主密码（可为空 → 用默认路径）
#[derive(Deserialize)]
struct VaultDaaReq {
    #[serde(default)]
    path: String,
    password: String,
}

#[derive(Deserialize)]
struct DaaAccessReq {
    hint: String,
}

#[derive(Deserialize)]
struct VaultEntryReq {
    #[serde(default)]
    group_path: Vec<String>,
    title: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    notes: String,
}

#[derive(Deserialize)]
struct VaultEntryRef {
    #[serde(default)]
    group_path: Vec<String>,
    title: String,
}

#[derive(Deserialize)]
struct VaultGroupReq {
    #[serde(default)]
    parent: Vec<String>,
    name: String,
}

#[derive(Deserialize)]
struct VaultGroupRef {
    path: Vec<String>,
}

/// vault 变更后保存并广播密文到已配对设备（多端同步）
async fn vault_save_and_broadcast(
    vault: &Arc<VaultService>,
    sync: &Arc<SyncService>,
) -> Result<(), String> {
    vault.save().map_err(|e| e.to_string())?;
    match vault.export_bytes() {
        Ok(bytes) => {
            sync.broadcast_payload("vault", "vault.kdbx", "application/octet-stream", &bytes)
                .await;
            Ok(())
        }
        Err(e) => Err(format!("导出密文失败: {}", e)),
    }
}

async fn handle_vault_request(
    method: &str,
    path: &str,
    body: &[u8],
    vault: &Arc<VaultService>,
    sync: &Arc<SyncService>,
) -> (&'static str, &'static str, Vec<u8>) {
    let ok = |v: serde_json::Value| {
        (
            "200 OK",
            "application/json",
            serde_json::to_vec(&v).unwrap_or_else(|_| b"{}".to_vec()),
        )
    };
    let err = |code: &'static str, e: String| {
        (
            code,
            "application/json",
            format!(r#"{{"error":"{}"}}"#, e.replace('"', "'")).into_bytes(),
        )
    };
    let bad_json =
        |e: serde_json::Error| err("400 Bad Request", format!("invalid json: {}", e));

    match (method, path) {
        ("GET", "/vault/status") => {
            let s = vault.status();
            ok(serde_json::json!({
                "exists": s.exists,
                "unlocked": s.unlocked,
                "entry_count": s.entry_count,
                "group_count": s.group_count,
                "path": vault.path().display().to_string(),
            }))
        }
        ("POST", "/vault/create") => {
            let req: VaultPasswordReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => return bad_json(e),
            };
            match vault.create(&req.password) {
                Ok(()) => ok(serde_json::json!({"created": true, "unlocked": true})),
                Err(e) => err("500 Internal Server Error", e.to_string()),
            }
        }
        ("POST", "/vault/unlock") => {
            let req: VaultPasswordReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => return bad_json(e),
            };
            match vault.unlock(&req.password) {
                Ok(()) => ok(serde_json::json!({"unlocked": true})),
                Err(e) => err("401 Unauthorized", e.to_string()),
            }
        }
        ("POST", "/vault/lock") => {
            vault.lock();
            ok(serde_json::json!({"locked": true}))
        }
        ("GET", "/vault/entries") => match vault.with_ref(|v| v.list_entries()) {
            Ok(Ok(list)) => {
                let val = serde_json::to_value(&list).unwrap_or_else(|_| serde_json::json!([]));
                ok(val)
            }
            Ok(Err(e)) | Err(e) => err("409 Conflict", e.to_string()),
        },
        ("GET", "/vault/entry") => {
            let req: VaultEntryRef = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => return bad_json(e),
            };
            match vault.with_ref(|v| v.get_entry(&req.group_path, &req.title)) {
                Ok(Ok(full)) => {
                    let val =
                        serde_json::to_value(&full).unwrap_or_else(|_| serde_json::json!({}));
                    ok(val)
                }
                Ok(Err(e)) | Err(e) => err("404 Not Found", e.to_string()),
            }
        }
        ("POST", "/vault/entry") => {
            let req: VaultEntryReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => return bad_json(e),
            };
            match vault.with_mut(|v| {
                v.add_entry(&req.group_path, &req.title, &req.username, &req.password, &req.url, &req.notes)
            }) {
                Ok(Ok(())) => match vault_save_and_broadcast(vault, sync).await {
                    Ok(()) => ok(serde_json::json!({"added": true})),
                    Err(e) => err("500 Internal Server Error", e),
                },
                Ok(Err(e)) => err("409 Conflict", e.to_string()),
                Err(e) => err("409 Conflict", e.to_string()),
            }
        }
        ("PUT", "/vault/entry") => {
            let req: VaultEntryReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => return bad_json(e),
            };
            match vault.with_mut(|v| {
                v.update_entry(&req.group_path, &req.title, &req.username, &req.password, &req.url, &req.notes)
            }) {
                Ok(Ok(())) => match vault_save_and_broadcast(vault, sync).await {
                    Ok(()) => ok(serde_json::json!({"updated": true})),
                    Err(e) => err("500 Internal Server Error", e),
                },
                Ok(Err(e)) => err("404 Not Found", e.to_string()),
                Err(e) => err("404 Not Found", e.to_string()),
            }
        }
        ("DELETE", "/vault/entry") => {
            let req: VaultEntryRef = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => return bad_json(e),
            };
            match vault.with_mut(|v| v.delete_entry(&req.group_path, &req.title)) {
                Ok(Ok(())) => match vault_save_and_broadcast(vault, sync).await {
                    Ok(()) => ok(serde_json::json!({"deleted": true})),
                    Err(e) => err("500 Internal Server Error", e),
                },
                Ok(Err(e)) => err("404 Not Found", e.to_string()),
                Err(e) => err("404 Not Found", e.to_string()),
            }
        }
        ("GET", "/vault/groups") => match vault.with_ref(|v| v.list_groups()) {
            Ok(Ok(list)) => {
                let val = serde_json::to_value(&list).unwrap_or_else(|_| serde_json::json!([]));
                ok(val)
            }
            Ok(Err(e)) | Err(e) => err("409 Conflict", e.to_string()),
        },
        ("POST", "/vault/group") => {
            let req: VaultGroupReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => return bad_json(e),
            };
            match vault.with_mut(|v| v.add_group(&req.parent, &req.name)) {
                Ok(Ok(())) => match vault_save_and_broadcast(vault, sync).await {
                    Ok(()) => ok(serde_json::json!({"added": true})),
                    Err(e) => err("500 Internal Server Error", e),
                },
                Ok(Err(e)) => err("409 Conflict", e.to_string()),
                Err(e) => err("409 Conflict", e.to_string()),
            }
        }
        ("DELETE", "/vault/group") => {
            let req: VaultGroupRef = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => return bad_json(e),
            };
            match vault.with_mut(|v| v.delete_group(&req.path)) {
                Ok(Ok(())) => match vault_save_and_broadcast(vault, sync).await {
                    Ok(()) => ok(serde_json::json!({"deleted": true})),
                    Err(e) => err("500 Internal Server Error", e),
                },
                Ok(Err(e)) => err("404 Not Found", e.to_string()),
                Err(e) => err("404 Not Found", e.to_string()),
            }
        }
        ("POST", "/vault/save") => match vault_save_and_broadcast(vault, sync).await {
            Ok(()) => ok(serde_json::json!({"saved": true, "synced": true})),
            Err(e) => err("500 Internal Server Error", e),
        },
        // ---- 数字身份（DAA）联动：保险箱条目与 DAA 加密库双向搬运 ----
        #[cfg(all(feature = "daa", not(target_os = "android")))]
        ("GET", "/vault/daa/status") => {
            let path = crate::vault_daa::default_daa_path();
            ok(serde_json::json!({
                "available": true,
                "default_path": path.display().to_string(),
                "exists": path.exists(),
            }))
        }
        #[cfg(all(feature = "daa", not(target_os = "android")))]
        ("POST", "/vault/daa/export") => {
            let req: VaultDaaReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => return bad_json(e),
            };
            let path = if req.path.trim().is_empty() {
                crate::vault_daa::default_daa_path()
            } else {
                std::path::PathBuf::from(req.path.trim())
            };
            // 解锁状态下把所有条目（含密码）取出来
            let collected = vault.with_ref(|v| {
                let list = v.list_entries()?;
                let mut full = Vec::with_capacity(list.len());
                for info in list {
                    full.push(v.get_entry(&info.group_path, &info.title)?);
                }
                Ok::<Vec<crate::vault::EntryFull>, crate::vault::VaultError>(full)
            });
            let entries = match collected {
                Ok(Ok(e)) => e,
                Ok(Err(e)) => return err("409 Conflict", e.to_string()),
                Err(e) => return err("409 Conflict", e.to_string()),
            };
            match crate::vault_daa::export_entries(&path, &req.password, &entries) {
                Ok((added, updated)) => ok(serde_json::json!({
                    "path": path.display().to_string(),
                    "added": added,
                    "updated": updated,
                    "total": entries.len(),
                })),
                Err(e) => err("500 Internal Server Error", e),
            }
        }
        #[cfg(all(feature = "daa", not(target_os = "android")))]
        ("POST", "/vault/daa/import") => {
            let req: VaultDaaReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => return bad_json(e),
            };
            let path = if req.path.trim().is_empty() {
                crate::vault_daa::default_daa_path()
            } else {
                std::path::PathBuf::from(req.path.trim())
            };
            let imported = match crate::vault_daa::import_entries(&path, &req.password) {
                Ok(v) => v,
                Err(e) => return err("400 Bad Request", e),
            };
            let mut added = 0usize;
            let mut updated = 0usize;
            let mut skipped = 0usize;
            let res = vault.with_mut(|v| {
                for e in &imported {
                    // 逐级建组：DAA 的 tags 还原成多级分组路径
                    for depth in 0..e.group_path.len() {
                        let parent = &e.group_path[..depth];
                        let name = &e.group_path[depth];
                        match v.add_group(parent, name) {
                            Ok(()) | Err(crate::vault::VaultError::Exists(_)) => {}
                            Err(err) => return Err(err),
                        }
                    }
                    match v.add_entry(
                        &e.group_path,
                        &e.title,
                        &e.username,
                        &e.password,
                        &e.url,
                        &e.notes,
                    ) {
                        Ok(()) => added += 1,
                        Err(crate::vault::VaultError::Exists(_)) => {
                            // 同名条目已存在 → 用 DAA 的值覆盖（DAA 是主库时的语义）
                            match v.update_entry(
                                &e.group_path,
                                &e.title,
                                &e.username,
                                &e.password,
                                &e.url,
                                &e.notes,
                            ) {
                                Ok(()) => updated += 1,
                                Err(_) => skipped += 1,
                            }
                        }
                        Err(_) => skipped += 1,
                    }
                }
                Ok(())
            });
            match res {
                Ok(Ok(())) => match vault_save_and_broadcast(vault, sync).await {
                    Ok(()) => ok(serde_json::json!({
                        "path": path.display().to_string(),
                        "added": added,
                        "updated": updated,
                        "skipped": skipped,
                        "total": imported.len(),
                    })),
                    Err(e) => err("500 Internal Server Error", e),
                },
                Ok(Err(e)) => err("500 Internal Server Error", e.to_string()),
                Err(e) => err("409 Conflict", e.to_string()),
            }
        }
        #[cfg(all(feature = "daa", not(target_os = "android")))]
        ("POST", "/vault/daa/request") => {
            let req: DaaAccessReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => return bad_json(e),
            };
            match crate::vault_daa::request_access(&req.hint) {
                Ok(access) => ok(serde_json::to_value(access).unwrap_or_default()),
                Err(e) => err("400 Bad Request", e),
            }
        }
        _ => err("404 Not Found", format!("unknown vault endpoint: {}", path)),
    }
}

fn build_response(status: &str, content_type: &str, body: &[u8]) -> String {
    let mut resp = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET,POST,OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\n\r\n",
        status,
        content_type,
        body.len()
    );
    resp.push_str(&String::from_utf8_lossy(body));
    resp
}

/// 提供设置面板静态文件服务
/// URL /settings/ → {exe_dir}/settings/index.html
/// URL /settings/assets/xxx.js → {exe_dir}/settings/assets/xxx.js
fn serve_static_file(url_path: &str) -> (&'static str, &'static str, Vec<u8>) {
    // 防止路径遍历攻击
    if url_path.contains("..") {
        return ("403 Forbidden", "text/plain", b"forbidden".to_vec());
    }

    // 获取 exe 所在目录（ime-core.exe 在 weasel/output/ 下，settings 也在该目录下）
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."));

    // 映射 URL 路径到文件系统路径
    let relative = url_path.trim_start_matches('/'); // settings/ 或 settings/assets/xxx.js
    let file_path = exe_dir.join(relative);

    // 如果是目录或以 / 结尾，返回 index.html
    let file_path = if file_path.is_dir() || url_path.ends_with('/') || url_path == "/settings" {
        file_path.join("index.html")
    } else {
        file_path
    };

    match std::fs::read(&file_path) {
        Ok(content) => {
            let ext = file_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("");
            let content_type = match ext {
                "html" => "text/html; charset=utf-8",
                "js" => "application/javascript; charset=utf-8",
                "mjs" => "application/javascript; charset=utf-8",
                "css" => "text/css; charset=utf-8",
                "svg" => "image/svg+xml",
                "png" => "image/png",
                "ico" => "image/x-icon",
                "json" => "application/json",
                "woff" => "font/woff",
                "woff2" => "font/woff2",
                "ttf" => "font/ttf",
                "wasm" => "application/wasm",
                _ => "application/octet-stream",
            };
            log::info!("[STATIC] 200 {} ({} bytes)", file_path.display(), content.len());
            ("200 OK", content_type, content)
        }
        Err(_) => {
            log::warn!("[STATIC] 404 {}", file_path.display());
            ("404 Not Found", "text/plain", b"not found".to_vec())
        }
    }
}

/// 学习接口请求体
#[derive(Deserialize)]
pub struct LearnRequest {
    pub context: String,
    pub selected: String,
}

/// 配置写入请求体
/// file: "default" | "weasel"
/// patch: { "key.path": value, ... }
/// deploy: 是否触发重新部署
#[derive(Deserialize)]
pub struct ConfigWriteRequest {
    pub file: String,
    pub patch: serde_json::Value,
    #[serde(default = "default_true")]
    pub deploy: bool,
}

fn default_true() -> bool {
    true
}

// ============================================================================
// 同步专用 HTTP 服务器（供 Android 端接收局域网同步数据）
// 仅处理 /sync/* 与 /health 端点，不依赖 ConfigService / AiService。
// ============================================================================

/// 启动同步专用 HTTP 服务器（Android 端使用）
pub async fn run_sync_http_server(sync_service: Arc<SyncService>, port: u16) -> Result<(), String> {
    let addr = format!("0.0.0.0:{}", port);
    let listener = TcpListener::bind(&addr)
        .await
        .map_err(|e| format!("Failed to bind {}: {}", addr, e))?;

    log::info!("[SYNC-HTTP] 同步服务器监听 http://{}", addr);

    loop {
        match listener.accept().await {
            Ok((stream, addr)) => {
                let sync = sync_service.clone();
                let src_ip = addr.ip().to_string();
                tokio::spawn(async move {
                    if let Err(e) = handle_sync_connection(stream, sync, src_ip).await {
                        log::error!("[SYNC-HTTP] connection error: {}", e);
                    }
                });
            }
            Err(e) => {
                log::warn!("[SYNC-HTTP] accept error: {}", e);
            }
        }
    }
}

async fn handle_sync_connection(
    mut stream: tokio::net::TcpStream,
    sync_service: Arc<SyncService>,
    src_ip: String,
) -> Result<(), String> {
    let mut buf = vec![0u8; 8192];
    let mut total = Vec::new();

    loop {
        let n = stream
            .read(&mut buf)
            .await
            .map_err(|e| format!("read: {}", e))?;
        if n == 0 {
            break;
        }
        total.extend_from_slice(&buf[..n]);
        if let Some(header_end) = find_header_end(&total) {
            let header_str = String::from_utf8_lossy(&total[..header_end]);
            let content_length = parse_content_length(&header_str);
            let body_start = header_end + 4;
            let body_have = total.len().saturating_sub(body_start);
            if body_have >= content_length {
                let body = if content_length > 0 {
                    total[body_start..body_start + content_length].to_vec()
                } else {
                    Vec::new()
                };
                let (status, content_type, body_out) =
                    handle_sync_request(&header_str, &body, &sync_service, &src_ip).await;
                let resp = build_response(status, content_type, &body_out);
                stream
                    .write_all(resp.as_bytes())
                    .await
                    .map_err(|e| format!("write: {}", e))?;
                return Ok(());
            }
        }
        if total.len() > 20 * 1024 * 1024 {
            let resp = build_response("413 Payload Too Large", "text/plain", b"too large");
            let _ = stream.write_all(resp.as_bytes()).await;
            return Ok(());
        }
    }
    Ok(())
}

async fn handle_sync_request(
    header: &str,
    body: &[u8],
    sync_service: &Arc<SyncService>,
    src_ip: &str,
) -> (&'static str, &'static str, Vec<u8>) {
    let mut lines = header.lines();
    let request_line = match lines.next() {
        Some(l) => l,
        None => return ("400 Bad Request", "text/plain", b"bad request".to_vec()),
    };
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");
    let path = path.split('?').next().unwrap_or(path);
    let is_local = src_ip == "127.0.0.1" || src_ip == "::1" || src_ip.starts_with("127.");
    let bt_peer_addr: Option<String> = if is_local {
        header.lines().skip(1).find_map(|line| {
            let (k, v) = line.split_once(':')?;
            if k.trim().eq_ignore_ascii_case(crate::bt_rfcomm::BT_ADDR_HEADER) {
                crate::bt_rfcomm::mac_addr_string(v.trim())
            } else {
                None
            }
        }).or_else(|| {
            if path == "/sync/pair" || path == "/sync/pair_response" {
                crate::bt_rfcomm::take_incoming_peer()
                    .and_then(|m| crate::bt_rfcomm::mac_addr_string(&m))
            } else {
                None
            }
        })
    } else {
        None
    };

    match (method, path) {
        ("POST", "/sync/clipboard") => {
            let req: serde_json::Value = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => {
                    let msg = format!(r#"{{"error":"invalid json: {}"}}"#, e);
                    return ("400 Bad Request", "application/json", msg.into_bytes());
                }
            };
            let text = req.get("text").and_then(|v| v.as_str()).unwrap_or("");
            let timestamp = req.get("timestamp").and_then(|v| v.as_u64()).unwrap_or(0);
            let device_id = req.get("device_id").and_then(|v| v.as_str()).unwrap_or("");
            sync_service.note_peer_endpoint(device_id, src_ip, None);
            let msg = crate::sync::SyncMessage::ClipboardSync {
                text: text.to_string(),
                timestamp,
                device_id: device_id.to_string(),
            };
            let _ = sync_service.handle_sync_message(msg);
            log::info!("[SYNC] 剪贴板接收: {} chars from {}", text.len(), device_id);
            ("200 OK", "application/json", br#"{"ok":true}"#.to_vec())
        }
        ("POST", "/sync/ai_stats") => {
            let req: serde_json::Value = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => {
                    let msg = format!(r#"{{"error":"invalid json: {}"}}"#, e);
                    return ("400 Bad Request", "application/json", msg.into_bytes());
                }
            };
            let device_id =
                req.get("device_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let word_freq: std::collections::HashMap<String, u32> = req
                .get("word_freq")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let bigram_freq: std::collections::HashMap<String, std::collections::HashMap<String, u32>> = req
                .get("bigram_freq")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let is_master = req.get("is_master").and_then(|v| v.as_bool()).unwrap_or(false);
            let msg = crate::sync::SyncMessage::AiStatsSync {
                word_freq,
                bigram_freq,
                device_id,
                is_master,
            };
            let _ = sync_service.handle_sync_message(msg);
            log::info!("[SYNC] AI 学习数据接收");
            ("200 OK", "application/json", br#"{"ok":true}"#.to_vec())
        }
        ("POST", "/sync/user_dict") => {
            let req: crate::sync::UserDictSyncReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(e) => {
                    let msg = format!(r#"{{"error":"invalid json: {}"}}"#, e);
                    return ("400 Bad Request", "application/json", msg.into_bytes());
                }
            };
            if !req.device_id.is_empty() && !sync_service.is_paired(&req.device_id) {
                log::warn!("[SYNC] 忽略未配对设备的词库同步: {}", req.device_id);
                return ("403 Forbidden", "application/json", br#"{"error":"not paired"}"#.to_vec());
            }
            let peer_port = req.port;
            sync_service.note_peer_endpoint(&req.device_id, src_ip, Some(peer_port));
            let received = sync_service.receive_user_dict(req.entries, req.hash);
            let out = serde_json::json!({"ok":true,"received":received});
            ("200 OK", "application/json", serde_json::to_vec(&out).unwrap_or_default())
        }
        ("GET", "/sync/devices") => {
            let devices = sync_service.get_devices();
            let json = serde_json::to_vec(&devices).unwrap_or_else(|_| b"[]".to_vec());
            ("200 OK", "application/json", json)
        }
        // 收到对端配对请求：口令一致则加入已配对列表，返回本机信息
        ("POST", "/sync/pair") => {
            let req: serde_json::Value = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(_) => return ("400 Bad Request", "application/json", br#"{"error":"invalid json"}"#.to_vec()),
            };
            let code = req.get("code").and_then(|v| v.as_str()).unwrap_or("");
            let peer_id = req.get("device_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if peer_id.is_empty() {
                return ("400 Bad Request", "application/json", br#"{"error":"missing device_id"}"#.to_vec());
            }
            let peer = crate::sync::PairedDevice {
                device_id: peer_id.clone(),
                device_name: req.get("device_name").and_then(|v| v.as_str()).unwrap_or("Unknown").to_string(),
                device_type: match req.get("device_type").and_then(|v| v.as_str()).unwrap_or("") {
                    "Windows" => crate::sync::DeviceType::Windows,
                    "Android" => crate::sync::DeviceType::Android,
                    _ => crate::sync::DeviceType::Other,
                },
                addr: bt_peer_addr.clone().unwrap_or_else(|| src_ip.to_string()),
                port: req.get("port").and_then(|v| v.as_u64()).unwrap_or(9877) as u16,
                is_master: req.get("is_master").and_then(|v| v.as_bool()).unwrap_or(false),
                paired_at: crate::sync::now_secs(),
                pairing_code: code.to_string(),
            };
            if sync_service.handle_pair_request(code, peer).is_some() {
                let json = serde_json::json!({
                    "status": "pending",
                    "device_id": sync_service.device_id(),
                    "device_name": sync_service.device_name(),
                    "device_type": sync_service.device_type().to_string(),
                    "port": sync_service.http_port(),
                    "is_master": sync_service.is_master(),
                });
                let json = serde_json::to_vec(&json).unwrap_or_else(|_| br#"{"status":"pending"}"#.to_vec());
                ("200 OK", "application/json", json)
            } else {
                ("403 Forbidden", "application/json", br#"{"error":"pairing code mismatch"}"#.to_vec())
            }
        }
        // 本机用户接受配对请求（设置页调用）
        ("POST", "/sync/pair_accept") => {
            let req: serde_json::Value = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(_) => return ("400 Bad Request", "application/json", br#"{"error":"invalid json"}"#.to_vec()),
            };
            let device_id = req.get("device_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let found = sync_service.get_pending_requests().into_iter().find(|p| p.device_id == device_id);
            match found {
                Some(pr) => {
                    let ok = sync_service.accept_pair_local(&pr);
                    let sync2 = sync_service.clone();
                    tokio::spawn(async move {
                        let _ = sync2.send_pair_response(&pr, true).await;
                    });
                    ("200 OK", "application/json", serde_json::to_vec(&serde_json::json!({"ok": ok, "paired": true})).unwrap_or_default())
                }
                None => ("404 Not Found", "application/json", br#"{"ok":false,"error":"no pending request"}"#.to_vec()),
            }
        }
        // 本机用户拒绝配对请求（设置页调用）
        ("POST", "/sync/pair_reject") => {
            let req: serde_json::Value = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(_) => return ("400 Bad Request", "application/json", br#"{"error":"invalid json"}"#.to_vec()),
            };
            let device_id = req.get("device_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let found = sync_service.get_pending_requests().into_iter().find(|p| p.device_id == device_id);
            match found {
                Some(pr) => {
                    let _ = sync_service.reject_pair_local(&pr);
                    let sync2 = sync_service.clone();
                    tokio::spawn(async move {
                        let _ = sync2.send_pair_response(&pr, false).await;
                    });
                    ("200 OK", "application/json", br#"{"ok":true,"paired":false}"#.to_vec())
                }
                None => ("404 Not Found", "application/json", br#"{"ok":false,"error":"no pending request"}"#.to_vec()),
            }
        }
        // 对端回传配对结果（被配对方接受/拒绝后调用）
        ("POST", "/sync/pair_response") => {
            let req: serde_json::Value = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(_) => return ("400 Bad Request", "application/json", br#"{"error":"invalid json"}"#.to_vec()),
            };
            let device_id = req.get("device_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let device_name = req.get("device_name").and_then(|v| v.as_str()).unwrap_or("Unknown").to_string();
            let device_type = match req.get("device_type").and_then(|v| v.as_str()).unwrap_or("") {
                "Windows" => crate::sync::DeviceType::Windows,
                "Android" => crate::sync::DeviceType::Android,
                _ => crate::sync::DeviceType::Other,
            };
            let port = req.get("port").and_then(|v| v.as_u64()).unwrap_or(9877) as u16;
            let is_master = req.get("is_master").and_then(|v| v.as_bool()).unwrap_or(false);
            let accepted = req.get("accepted").and_then(|v| v.as_bool()).unwrap_or(false);
            // 【哒哒输入法】对端回传配对结果时带配对码，保存后不再显示「旧版配对」
            let pair_code = req.get("code").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let peer_addr = bt_peer_addr.clone().unwrap_or_else(|| src_ip.to_string());
            sync_service.handle_pair_response(&device_id, &device_name, device_type, &peer_addr, port, is_master, &pair_code, accepted);
            ("200 OK", "application/json", br#"{"ok":true}"#.to_vec())
        }
        // 向指定已发现设备发起配对（蓝牙式：目标端校验口令并挂起请求，等对方用户确认）
        ("POST", "/sync/pair_to") => {
            let req: serde_json::Value = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(_) => return ("400 Bad Request", "application/json", br#"{"error":"invalid json"}"#.to_vec()),
            };
            let addr = req.get("addr").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let port = req.get("port").and_then(|v| v.as_u64()).unwrap_or(9877) as u16;
            let code = req.get("code").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if addr.is_empty() || code.is_empty() {
                return ("400 Bad Request", "application/json", br#"{"error":"missing addr/code"}"#.to_vec());
            }
            let outcome = sync_service.pair_to(&addr, port, &code).await;
            let outcome_str = match outcome {
                crate::sync::PairOutcome::Pending => "pending",
                crate::sync::PairOutcome::Paired => "paired",
                crate::sync::PairOutcome::Rejected => "rejected",
            };
            let json = serde_json::json!({"outcome": outcome_str});
            ("200 OK", "application/json", serde_json::to_vec(&json).unwrap_or_default())
        }
        // 接收图片/文件负载（JSON + base64）
        ("POST", "/sync/payload") => {
            let req: serde_json::Value = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(_) => return ("400 Bad Request", "application/json", br#"{"error":"invalid json"}"#.to_vec()),
            };
            let kind = req.get("kind").and_then(|v| v.as_str()).unwrap_or("file").to_string();
            let name = req.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let mime = req.get("mime").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let device_id = req.get("device_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let data_b64 = req.get("data_b64").and_then(|v| v.as_str()).unwrap_or("");
            let data = crate::sync::base64_decode(data_b64);
            if data.is_empty() {
                return ("400 Bad Request", "application/json", br#"{"error":"empty payload"}"#.to_vec());
            }
            sync_service.note_peer_endpoint(&device_id, src_ip, None);
            sync_service.receive_payload(&kind, &name, &mime, data, &device_id);
            ("200 OK", "application/json", br#"{"ok":true}"#.to_vec())
        }
        ("GET", "/sync/status") => {
            let devices = sync_service.get_devices();
            let paired = sync_service.get_paired();
            let json = serde_json::json!({
                "device_id": sync_service.device_id(),
                "device_name": sync_service.device_name(),
                "http_port": sync_service.http_port(),
                "is_master": sync_service.is_master(),
                "in_pairing_mode": sync_service.in_pairing_mode(),
                "my_pairing_code": sync_service.my_pairing_code(),
                "discovered_devices": devices.len(),
                "devices": devices,
                "paired": paired,
                "pending_requests": sync_service.get_pending_requests(),
                "last_pair_result": sync_service.take_pair_result(),
                "last_user_dict_sync_at": sync_service.last_user_dict_sync_at(),
            });
            let json = serde_json::to_vec(&json).unwrap_or_else(|_| b"{}".to_vec());
            ("200 OK", "application/json", json)
        }
        ("GET", "/health") => (
            "200 OK",
            "application/json",
            br#"{"status":"ok","platform":"android"}"#.to_vec(),
        ),
        _ => ("404 Not Found", "text/plain", b"not found".to_vec()),
    }
}

#[cfg(test)]
mod origin_guard_tests {
    use super::origin_is_local;

    /// 原生调用方（curl / 设置程序代理 / Linux 面板 / 安卓 JNI）不带 Origin
    #[test]
    fn missing_origin_is_allowed() {
        assert!(origin_is_local("GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"));
    }

    /// 本机来源的浏览器（设置界面、本地调试页）照常放行
    #[test]
    fn local_origins_are_allowed() {
        assert!(origin_is_local("GET / HTTP/1.1\r\nOrigin: http://127.0.0.1:13210\r\n"));
        assert!(origin_is_local("Origin: https://localhost\r\n"));
        assert!(origin_is_local("origin: http://[::1]:8080\r\n"));
    }

    /// 恶意网页的跨源请求必须挡住（file:// 的 null 也算）
    #[test]
    fn foreign_origins_are_rejected() {
        assert!(!origin_is_local("Origin: https://evil.example.com\r\n"));
        assert!(!origin_is_local("Origin: null\r\n"));
        // 前缀伪装不能通过：host 必须整体等于本机名
        assert!(!origin_is_local("Origin: http://127.0.0.1.evil.com\r\n"));
        assert!(!origin_is_local("Origin: http://localhost.evil.com:80\r\n"));
    }
}