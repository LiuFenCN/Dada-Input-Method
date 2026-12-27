//! JNI bindings for Dadashurufa IME Core (Android)
//!
//! 提供 Java/Kotlin 可调用的接口：
//! - init(dataDir): 初始化 RIME 引擎 + AI 服务
//! - rerank(input, candidates, context): AI 候选词重排
//! - learn(context, selected): 学习用户选词
//! - getDevices(): 获取已发现设备列表
//! - syncClipboard(text): 同步剪贴板到局域网
//! - getSyncStatus(): 获取同步状态
//! - getHealth(): 健康检查

use jni::objects::{JByteArray, JClass, JObject, JString, JValue, JValueGen};
use jni::sys::{jstring, jarray, jboolean, jint};
use jni::JNIEnv;
use std::sync::{Arc, OnceLock};

use ime_core::ai::{AiRerankRequest, AiService, ContextAiService};
use ime_core::decoder::UserDict;
use ime_core::sync::{SyncService, DeviceType};
use ime_core::vault::VaultService;
use std::path::PathBuf;

/// 解码核心 JNI 桥（替换 Rime 的解码层）
mod decoder_jni;

/// 全局状态（初始化后保持存活）
struct AndroidState {
    ai_service: Arc<dyn AiService>,
    sync_service: Arc<SyncService>,
    #[allow(dead_code)]
    runtime: tokio::runtime::Runtime,
    /// 最近一次「主动发起配对」的结果（"pending"/"paired"/"rejected"），UI 取走一次。
    last_pair_outcome: Arc<std::sync::Mutex<Option<String>>>,
}

static STATE: OnceLock<AndroidState> = OnceLock::new();

/// 初始化日志（Android logcat）
#[cfg(target_os = "android")]
fn init_android_logger() {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("DadashurufaIME"),
    );
}

#[cfg(not(target_os = "android"))]
fn init_android_logger() {}

/// Java: com.dadashurufa.ime.ImeCore.init(dataDir: String): Boolean
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_init(
    mut env: JNIEnv,
    _class: JClass,
    data_dir: JString,
    android_id: JString,
) -> jni::sys::jboolean {
    init_android_logger();
    log::info!("[JNI] init called");

    let data_dir: String = match env.get_string(&data_dir) {
        Ok(s) => s.into(),
        Err(_) => return jni::sys::JNI_FALSE,
    };
    log::info!("[JNI] data_dir = {}", data_dir);

    // 稳定设备标识（Android ANDROID_ID）：重装应用后不变 → dadasync.json 丢失时
    // device_id 仍由它派生，避免「更新/重装后设备匹配失效」。
    let android_id: String = match env.get_string(&android_id) {
        Ok(s) => s.into(),
        Err(_) => String::new(),
    };
    log::info!("[JNI] android_id = {}", android_id);

    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            log::error!("[JNI] Failed to create runtime: {}", e);
            return jni::sys::JNI_FALSE;
        }
    };

    let ai_service: Arc<dyn AiService> = Arc::new(ContextAiService::new(&data_dir));
    log::info!("[JNI] AI service initialized");

    // ws_port=15986（未使用，仅占位）；http_port=15987 用于局域网同步（避开 Windows 保留区间）
    // persist_dir=dataDir（filesDir），存放 dadasync.json（设备身份/配对/主设备标志）
    // android_id 作为稳定 id 种子：重装后 device_id 不变，设备匹配不失效
    let mut sync_service = SyncService::new_with_seed(
        "Dadashurufa-Android", DeviceType::Android, 15986, &data_dir, Some(&android_id));
    sync_service.set_http_port(15987);
    let sync_service = Arc::new(sync_service);
    log::info!("[JNI] Sync service created: device_id={}", sync_service.device_id());

    match sync_service.start_mdns() {
        Ok(()) => log::info!("[JNI] mDNS started"),
        Err(e) => log::warn!("[JNI] mDNS start failed: {}", e),
    }

    // UDP 信标（发现兜底；Android 上 mDNS 常失效，信标是主发现通道）
    match sync_service.start_beacon() {
        Ok(()) => log::info!("[JNI] UDP beacon started"),
        Err(e) => log::warn!("[JNI] UDP beacon start failed: {}", e),
    }

    // 启动同步专用 HTTP 服务器，接收局域网其他设备推送的剪贴板/AI 统计
    let sync_for_http = sync_service.clone();
    runtime.spawn(async move {
        log::info!("[JNI] 启动同步 HTTP 服务器 (port 15987)");
        if let Err(e) = ime_core::http_server::run_sync_http_server(sync_for_http, 15987).await {
            log::error!("[JNI] sync HTTP server error: {}", e);
        }
    });

    // 词库/自学习跨端同步轮询（每 5 秒：合并对端快照进解码会话 + 广播本地快照）。
    // 双向对等合并：两端都在打字，权重取最大值收敛；内容不变不重复广播。
    // 性能：仅在本地词库有变更（dirty）时才生成全量快照，避免每次轮询都持解码锁
    // 序列化整个词库造成打字卡顿（此前每 2 秒全量快照 + 哈希，配对后锁竞争明显）。
    let sync_for_ud = sync_service.clone();
    runtime.spawn(async move {
        let mut last_hash = String::new();
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            // 1) 接收对端词库快照 → 合并进解码会话（FIFO 队列，多设备同时推送不丢；幂等 max 不膨胀）
            while let Some((entries, _hash)) = sync_for_ud.take_user_dict() {
                let changed = crate::decoder_jni::access_session_mut(|s| {
                    s.merge_user_dict_entries(&entries)
                })
                .unwrap_or(0);
                if changed > 0 {
                    log::info!("[SYNC] 合并对端词库进解码会话: {} 条目变更", changed);
                }
            }
            // 2) 广播本地快照给已配对设备：
            //    - 首次配对后即使本地词库没有新变更（!dirty）也主动发一次完整快照，
            //      否则新配对设备要等本机下次打字才能收到词库；
            //    - 之后仅本地词库有变更时才全量快照 + 哈希，内容未变不重复广播。
            if sync_for_ud.get_paired().is_empty() {
                last_hash.clear();
                continue;
            }
            let need_initial = last_hash.is_empty();
            let snapshot = crate::decoder_jni::access_session_mut(|s| {
                if !s.user_dict_dirty() && !need_initial {
                    return None;
                }
                s.mark_user_dict_clean();
                Some(s.user_dict_snapshot())
            })
            .flatten();
            let Some(snapshot) = snapshot else { continue; };
            let hash = UserDict::user_dict_hash(&snapshot);
            if snapshot.is_empty() || hash == last_hash {
                last_hash = hash;
                continue;
            }
            last_hash = hash;
            sync_for_ud.broadcast_user_dict(&snapshot).await;
        }
    });

    let state = AndroidState {
        ai_service,
        sync_service,
        runtime,
        last_pair_outcome: Arc::new(std::sync::Mutex::new(None)),
    };

    match STATE.set(state) {
        Ok(()) => {
            log::info!("[JNI] init success");
            jni::sys::JNI_TRUE
        }
        Err(_) => {
            log::error!("[JNI] Already initialized");
            jni::sys::JNI_TRUE
        }
    }
}

/// Java: com.dadashurufa.ime.ImeCore.rerank(input, candidates[], context): int[]
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_rerank(
    mut env: JNIEnv,
    _class: JClass,
    input: JString,
    candidates: JObject,
    context: JString,
) -> jarray {
    let state = match STATE.get() {
        Some(s) => s,
        None => return std::ptr::null_mut(),
    };

    let input: String = env.get_string(&input).map(|s| s.into()).unwrap_or_default();
    let context: String = env.get_string(&context).map(|s| s.into()).unwrap_or_default();
    let candidates_vec = extract_string_list(&mut env, &candidates);

    if candidates_vec.is_empty() {
        return std::ptr::null_mut();
    }

    let req = AiRerankRequest {
        input,
        candidates: candidates_vec,
        context: if context.is_empty() { None } else { Some(context) },
    };

    match state.ai_service.rerank(&req) {
        Ok(resp) => {
            log::info!("[JNI] rerank ok: order={:?}", resp.order);
            let order_i32: Vec<i32> = resp.order.iter().map(|&x| x as i32).collect();
            let len = order_i32.len() as i32;
            match env.new_int_array(len) {
                Ok(arr) => {
                    let _ = env.set_int_array_region(&arr, 0, &order_i32);
                    arr.into_raw()
                }
                Err(e) => {
                    log::error!("[JNI] new_int_array failed: {}", e);
                    std::ptr::null_mut()
                }
            }
        }
        Err(e) => {
            log::error!("[JNI] rerank error: {}", e);
            std::ptr::null_mut()
        }
    }
}

/// Java: com.dadashurufa.ime.ImeCore.learn(context, selected)
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_learn(
    mut env: JNIEnv,
    _class: JClass,
    context: JString,
    selected: JString,
) {
    let state = match STATE.get() {
        Some(s) => s,
        None => return,
    };

    let context: String = env.get_string(&context).map(|s| s.into()).unwrap_or_default();
    let selected: String = env.get_string(&selected).map(|s| s.into()).unwrap_or_default();

    state.ai_service.learn(&context, &selected);
    log::info!("[JNI] learn: context={}, selected={}", context, selected);
}

/// Java: com.dadashurufa.ime.ImeCore.getDevices(): String (JSON)
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_getDevices(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    let state = match STATE.get() {
        Some(s) => s,
        None => {
            let s = env.new_string("{}").unwrap_or_default();
            return s.into_raw();
        }
    };

    let devices = state.sync_service.get_devices();
    let json = serde_json::to_string(&devices).unwrap_or_else(|_| "[]".to_string());

    env.new_string(&json)
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

/// Java: com.dadashurufa.ime.ImeCore.syncClipboard(text)
///
/// 将剪贴板文本广播到所有已发现的局域网设备（异步 POST 到各设备 /sync/clipboard）。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_syncClipboard(
    mut env: JNIEnv,
    _class: JClass,
    text: JString,
) {
    let state = match STATE.get() {
        Some(s) => s,
        None => return,
    };

    let text: String = env.get_string(&text).map(|s| s.into()).unwrap_or_default();
    log::info!("[JNI] syncClipboard: {} chars (broadcasting)", text.len());
    let sync = state.sync_service.clone();
    state.runtime.spawn(async move {
        sync.broadcast_clipboard(&text).await;
    });
}

/// Java: com.dadashurufa.ime.ImeCore.pollReceivedClipboard(): String
///
/// 轮询从局域网其他设备接收到的剪贴板文本。
/// 返回最新一次收到的文本，没有则返回 null。
/// Kotlin 侧应定期调用此方法，若返回非 null 则写入 Android 系统剪贴板。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_pollReceivedClipboard(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    let state = match STATE.get() {
        Some(s) => s,
        None => return std::ptr::null_mut(),
    };

    let text = state
        .sync_service
        .clipboard_rx
        .lock()
        .ok()
        .and_then(|mut rx| rx.take())
        .map(|(text, _ts)| text);

    match text {
        Some(t) => {
            log::info!("[JNI] pollReceivedClipboard: {} chars", t.len());
            env.new_string(&t)
                .map(|s| s.into_raw())
                .unwrap_or(std::ptr::null_mut())
        }
        None => std::ptr::null_mut(),
    }
}

/// Java: com.dadashurufa.ime.ImeCore.getSyncStatus(): String (JSON)
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_getSyncStatus(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    let state = match STATE.get() {
        Some(s) => s,
        None => {
            let s = env.new_string("{}").unwrap_or_default();
            return s.into_raw();
        }
    };

    let devices = state.sync_service.get_devices();
    let json = serde_json::json!({
        "device_id": state.sync_service.device_id(),
        "device_name": state.sync_service.device_name(),
        "ws_port": state.sync_service.ws_port(),
        "discovered_devices": devices.len(),
        "devices": devices,
    });
    let json_str = serde_json::to_string(&json).unwrap_or_else(|_| "{}".to_string());

    env.new_string(&json_str)
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

/// Java: com.dadashurufa.ime.ImeCore.getHealth(): String
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_getHealth(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    let json = r#"{"status":"ok","platform":"android"}"#;
    env.new_string(json)
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

// =====================================================================
// 跨端互联管理接口（对应「跨端互联」设置页）
// =====================================================================

/// Java: ImeCore.setDeviceName(name: String): Boolean
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_setDeviceName(
    mut env: JNIEnv,
    _class: JClass,
    name: JString,
) -> jboolean {
    let state = match STATE.get() {
        Some(s) => s,
        None => return jni::sys::JNI_FALSE,
    };
    let name: String = env.get_string(&name).map(|s| s.into()).unwrap_or_default();
    if name.trim().is_empty() {
        return jni::sys::JNI_FALSE;
    }
    state.sync_service.set_device_name(name.trim());
    log::info!("[JNI] setDeviceName: {}", state.sync_service.device_name());
    jni::sys::JNI_TRUE
}

/// Java: ImeCore.registerBtTunnel(mac: String, port: Int): Boolean
/// Kotlin 侧为本机已系统配对的蓝牙设备建立本地 TCP 隧道后，把端口登记进 Rust 核心。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_registerBtTunnel(
    mut env: JNIEnv,
    _class: JClass,
    mac: JString,
    port: jint,
) -> jboolean {
    let mac: String = env.get_string(&mac).map(|s| s.into()).unwrap_or_default();
    if port <= 0 || port > 65535 {
        return jni::sys::JNI_FALSE;
    }
    ime_core::bt_rfcomm::register_tunnel(&mac, port as u16);
    log::info!("[JNI] registerBtTunnel: {} -> 127.0.0.1:{}", mac, port);
    jni::sys::JNI_TRUE
}

/// Java: ImeCore.pushBtIncomingPeer(mac: String): Boolean
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_pushBtIncomingPeer(
    mut env: JNIEnv,
    _class: JClass,
    mac: JString,
) -> jboolean {
    let mac: String = env.get_string(&mac).map(|s| s.into()).unwrap_or_default();
    ime_core::bt_rfcomm::push_incoming_peer(&mac);
    log::info!("[JNI] pushBtIncomingPeer: {}", mac);
    jni::sys::JNI_TRUE
}

/// Java: ImeCore.setBtLocalAddr(mac: String): Boolean
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_setBtLocalAddr(
    mut env: JNIEnv,
    _class: JClass,
    mac: JString,
) -> jboolean {
    let mac: String = env.get_string(&mac).map(|s| s.into()).unwrap_or_default();
    ime_core::bt_rfcomm::set_local_mac(&mac);
    log::info!("[JNI] setBtLocalAddr: {}", mac);
    jni::sys::JNI_TRUE
}

/// Java: ImeCore.setMaster(master: Boolean): Boolean
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_setMaster(
    env: JNIEnv,
    _class: JClass,
    master: jboolean,
) -> jboolean {
    let state = match STATE.get() {
        Some(s) => s,
        None => return jni::sys::JNI_FALSE,
    };
    state.sync_service.set_master(master == jni::sys::JNI_TRUE);
    log::info!("[JNI] setMaster: {}", state.sync_service.is_master());
    jni::sys::JNI_TRUE
}

/// Java: ImeCore.enterPairing(code: String): Boolean
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_enterPairing(
    mut env: JNIEnv,
    _class: JClass,
    code: JString,
) -> jboolean {
    let state = match STATE.get() {
        Some(s) => s,
        None => return jni::sys::JNI_FALSE,
    };
    let code: String = env.get_string(&code).map(|s| s.into()).unwrap_or_default();
    if state.sync_service.enter_pairing(&code) {
        log::info!("[JNI] enterPairing: 进入配对模式");
        jni::sys::JNI_TRUE
    } else {
        jni::sys::JNI_FALSE
    }
}

/// Java: ImeCore.exitPairing(): Boolean
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_exitPairing(
    env: JNIEnv,
    _class: JClass,
) -> jboolean {
    let state = match STATE.get() {
        Some(s) => s,
        None => return jni::sys::JNI_FALSE,
    };
    state.sync_service.set_pairing_code("");
    log::info!("[JNI] exitPairing");
    jni::sys::JNI_TRUE
}

/// Java: ImeCore.resetMyPairingCode(): String（重新生成本机配对码，返回新码）
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_resetMyPairingCode(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    let state = match STATE.get() {
        Some(s) => s,
        None => {
            let s = env.new_string("").unwrap_or_default();
            return s.into_raw();
        }
    };
    let code = state.sync_service.reset_my_pairing_code();
    log::info!("[JNI] resetMyPairingCode: {}", code);
    env.new_string(&code)
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

/// Java: ImeCore.pairAll(): Int（异步发起，立即返回；结果轮询 getSyncStatus 的 paired 列表）
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_pairAll(
    _env: JNIEnv,
    _class: JClass,
) -> jint {
    let state = match STATE.get() {
        Some(s) => s,
        None => return 0,
    };
    let sync = state.sync_service.clone();
    state.runtime.spawn(async move {
        let n = sync.pair_with_all_discovered().await;
        log::info!("[JNI] pairAll 完成，配对成功 {} 台", n);
    });
    0
}

/// Java: ImeCore.getPaired(): String（JSON 数组）
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_getPaired(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    let state = match STATE.get() {
        Some(s) => s,
        None => {
            let s = env.new_string("[]").unwrap_or_default();
            return s.into_raw();
        }
    };
    let paired = state.sync_service.get_paired();
    let json = serde_json::to_string(&paired).unwrap_or_else(|_| "[]".to_string());
    env.new_string(&json)
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

/// Java: ImeCore.removePaired(deviceId: String): Boolean
/// 移除本地配对记录，并通知对端同步移除本机（两端配对列表保持一致）。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_removePaired(
    mut env: JNIEnv,
    _class: JClass,
    device_id: JString,
) -> jboolean {
    let state = match STATE.get() {
        Some(s) => s,
        None => return jni::sys::JNI_FALSE,
    };
    let device_id: String = env.get_string(&device_id).map(|s| s.into()).unwrap_or_default();
    if device_id.is_empty() {
        return jni::sys::JNI_FALSE;
    }
    // 先取被移除设备信息（通知对端用），再移除本地
    let peer = state
        .sync_service
        .get_paired()
        .into_iter()
        .find(|p| p.device_id == device_id);
    if state.sync_service.remove_paired(&device_id) {
        if let Some(peer) = peer {
            let sync = state.sync_service.clone();
            state.runtime.spawn(async move {
                sync.notify_unpaired(&peer).await;
            });
        }
        jni::sys::JNI_TRUE
    } else {
        jni::sys::JNI_FALSE
    }
}

/// Java: ImeCore.pollPayload(): String?（JSON：{kind,name,mime,data_b64,timestamp,device_id}）
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_pollPayload(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    let state = match STATE.get() {
        Some(s) => s,
        None => return std::ptr::null_mut(),
    };
    match state.sync_service.take_payload() {
        Some(item) => {
            let json = serde_json::json!({
                "kind": item.kind,
                "name": item.name,
                "mime": item.mime,
                "data_b64": ime_core::sync::base64_encode(&item.data),
                "timestamp": item.timestamp,
                "device_id": item.device_id,
            });
            let s = serde_json::to_string(&json).unwrap_or_else(|_| "{}".to_string());
            log::info!("[JNI] pollPayload: {} chars json", s.len());
            env.new_string(&s).map(|x| x.into_raw()).unwrap_or(std::ptr::null_mut())
        }
        None => std::ptr::null_mut(),
    }
}

/// Java: ImeCore.broadcastPayload(kind, name, mime, data: ByteArray): Boolean
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_broadcastPayload(
    mut env: JNIEnv,
    _class: JClass,
    kind: JString,
    name: JString,
    mime: JString,
    data: JByteArray,
) -> jboolean {
    let state = match STATE.get() {
        Some(s) => s,
        None => return jni::sys::JNI_FALSE,
    };
    let kind: String = env.get_string(&kind).map(|s| s.into()).unwrap_or_default();
    let name: String = env.get_string(&name).map(|s| s.into()).unwrap_or_default();
    let mime: String = env.get_string(&mime).map(|s| s.into()).unwrap_or_default();
    let data = env.convert_byte_array(&data).unwrap_or_default();
    let data: Vec<u8> = data.into_iter().map(|b| b as u8).collect();
    log::info!("[JNI] broadcastPayload: kind={} name={} size={}", kind, name, data.len());
    let sync = state.sync_service.clone();
    state.runtime.spawn(async move {
        sync.broadcast_payload(&kind, &name, &mime, &data).await;
    });
    jni::sys::JNI_TRUE
}

/// Java: ImeCore.getSyncStatusFull(): String（JSON：设备名/主设备/配对模式/已配对/已发现）
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_getSyncStatusFull(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    let state = match STATE.get() {
        Some(s) => s,
        None => {
            let s = env.new_string("{}").unwrap_or_default();
            return s.into_raw();
        }
    };
    let devices = state.sync_service.get_devices();
    let paired = state.sync_service.get_paired();
    let json = serde_json::json!({
        "device_id": state.sync_service.device_id(),
        "device_name": state.sync_service.device_name(),
        "http_port": state.sync_service.http_port(),
        "is_master": state.sync_service.is_master(),
        "in_pairing_mode": state.sync_service.in_pairing_mode(),
        "my_pairing_code": state.sync_service.my_pairing_code(),
        "discovered_devices": devices.len(),
        "devices": devices,
        "paired": paired,
        "pending_requests": state.sync_service.get_pending_requests(),
        "last_pair_result": state.sync_service.take_pair_result(),
    });
    let s = serde_json::to_string(&json).unwrap_or_else(|_| "{}".to_string());
    env.new_string(&s).map(|x| x.into_raw()).unwrap_or(std::ptr::null_mut())
}

/// Java: ImeCore.pairWith(addr: String, port: Int, code: String): Boolean
/// 主动向指定设备发起配对（蓝牙式：目标端挂起请求，等对方用户确认）。
/// 立即返回是否成功发起；结果（pending/paired/rejected）由 takePairOutcome 取走。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_pairWith(
    mut env: JNIEnv,
    _class: JClass,
    addr: JString,
    port: jint,
    code: JString,
) -> jboolean {
    let state = match STATE.get() {
        Some(s) => s,
        None => return jni::sys::JNI_FALSE,
    };
    let addr: String = env.get_string(&addr).map(|s| s.into()).unwrap_or_default();
    let code: String = env.get_string(&code).map(|s| s.into()).unwrap_or_default();
    if addr.is_empty() || port <= 0 || code.is_empty() {
        return jni::sys::JNI_FALSE;
    }
    let sync = state.sync_service.clone();
    let outcome_slot = state.last_pair_outcome.clone();
    let addr_c = addr.clone();
    state.runtime.spawn(async move {
        let out = sync.pair_to(&addr_c, port as u16, &code).await;
        let mut label = match out {
            ime_core::sync::PairOutcome::Pending => "pending",
            ime_core::sync::PairOutcome::Paired => "paired",
            ime_core::sync::PairOutcome::Rejected => "rejected",
        };
        // 单向网络兜底：对方接受配对后回传的 /sync/pair_response 可能因对方连不回本机
        // 而失败（如手机与电脑跨网段只允许手机访问电脑）。此时主动轮询对方 /sync/status，
        // 发现对方的 paired 列表已包含本机 device_id 时，本地补记配对记录并进入词库同步。
        if label == "pending" {
            let started = std::time::Instant::now();
            let client = reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(2))
                .build()
                .ok();
            let status_url = format!("http://{}:{}/sync/status", addr_c, port);
            while started.elapsed() < std::time::Duration::from_secs(120) {
                // 若对方已成功回传，本地已在 paired 里，直接收工
                if sync.get_paired().iter().any(|p| p.device_id == sync.device_id()) {
                    label = "paired";
                    break;
                }
                if let Some(c) = client.as_ref() {
                    if let Ok(resp) = c.get(&status_url).send().await {
                        if resp.status().is_success() {
                            if let Ok(json) = resp.json::<serde_json::Value>().await {
                                if let Some(arr) = json.get("paired").and_then(|v| v.as_array()) {
                                    if let Some(p) = arr.iter().find(|p| {
                                        p.get("device_id").and_then(|v| v.as_str())
                                            == Some(sync.device_id())
                                    }) {
                                        let pc_id = json
                                            .get("device_id")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("");
                                        if pc_id.is_empty() || pc_id == sync.device_id() {
                                            break;
                                        }
                                        let pc_name = json
                                            .get("device_name")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("Unknown");
                                        let dev_type = match json
                                            .get("device_type")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("")
                                        {
                                            "Windows" => DeviceType::Windows,
                                            "Android" => DeviceType::Android,
                                            _ if pc_id.contains("windows") => DeviceType::Windows,
                                            _ if pc_id.contains("android") => DeviceType::Android,
                                            _ => DeviceType::Other,
                                        };
                                        let peer = ime_core::sync::PairedDevice {
                                            device_id: pc_id.to_string(),
                                            device_name: pc_name.to_string(),
                                            device_type: dev_type,
                                            addr: addr_c.clone(),
                                            port: json
                                                .get("http_port")
                                                .and_then(|v| v.as_u64())
                                                .unwrap_or(port as u64)
                                                as u16,
                                            is_master: json
                                                .get("is_master")
                                                .and_then(|v| v.as_bool())
                                                .unwrap_or(false),
                                            paired_at: std::time::SystemTime::now()
                                                .duration_since(std::time::UNIX_EPOCH)
                                                .map(|d| d.as_secs())
                                                .unwrap_or(0),
                                            pairing_code: code.clone(),
                                        };
                                        sync.add_paired(peer);
                                        if sync.in_pairing_mode() {
                                            sync.set_pairing_code("");
                                        }
                                        log::info!("[JNI] 轮询确认对方已接受配对: {}:{}", addr_c, port);
                                        label = "paired";
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
                if label == "paired" { break; }
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
            if label == "pending" {
                label = "rejected";
            }
        }
        if let Ok(mut slot) = outcome_slot.lock() {
            *slot = Some(label.to_string());
        }
        log::info!("[JNI] pairWith({}:{}) result={}", addr_c, port, label);
    });
    log::info!("[JNI] pairWith 已发起: {}:{}", addr, port);
    jni::sys::JNI_TRUE
}

/// Java: ImeCore.takePairOutcome(): String?（"pending"/"paired"/"rejected"，取走一次）
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_takePairOutcome(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    let state = match STATE.get() {
        Some(s) => s,
        None => return std::ptr::null_mut(),
    };
    let v = state
        .last_pair_outcome
        .lock()
        .ok()
        .and_then(|mut slot| slot.take());
    match v {
        Some(label) => env
            .new_string(&label)
            .map(|s| s.into_raw())
            .unwrap_or(std::ptr::null_mut()),
        None => std::ptr::null_mut(),
    }
}

/// Java: ImeCore.acceptPairRequest(deviceId: String): Boolean
/// 接受对端配对请求：加入已配对 + 回传 accepted=true 给发起方。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_acceptPairRequest(
    mut env: JNIEnv,
    _class: JClass,
    device_id: JString,
) -> jboolean {
    let state = match STATE.get() {
        Some(s) => s,
        None => return jni::sys::JNI_FALSE,
    };
    let device_id: String = env.get_string(&device_id).map(|s| s.into()).unwrap_or_default();
    let found = state
        .sync_service
        .get_pending_requests()
        .into_iter()
        .find(|p| p.device_id == device_id);
    match found {
        Some(pr) => {
            let ok = state.sync_service.accept_pair_local(&pr);
            let sync = state.sync_service.clone();
            state.runtime.spawn(async move {
                let _ = sync.send_pair_response(&pr, true).await;
            });
            jni::sys::JNI_TRUE
        }
        None => jni::sys::JNI_FALSE,
    }
}

/// Java: ImeCore.rejectPairRequest(deviceId: String): Boolean
/// 拒绝对端配对请求：移除待确认请求 + 回传 accepted=false 给发起方。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_rejectPairRequest(
    mut env: JNIEnv,
    _class: JClass,
    device_id: JString,
) -> jboolean {
    let state = match STATE.get() {
        Some(s) => s,
        None => return jni::sys::JNI_FALSE,
    };
    let device_id: String = env.get_string(&device_id).map(|s| s.into()).unwrap_or_default();
    let found = state
        .sync_service
        .get_pending_requests()
        .into_iter()
        .find(|p| p.device_id == device_id);
    match found {
        Some(pr) => {
            let _ = state.sync_service.reject_pair_local(&pr);
            let sync = state.sync_service.clone();
            state.runtime.spawn(async move {
                let _ = sync.send_pair_response(&pr, false).await;
            });
            jni::sys::JNI_TRUE
        }
        None => jni::sys::JNI_FALSE,
    }
}

/// 从 Java ArrayList<String> 提取字符串列表
fn extract_string_list(env: &mut JNIEnv, list: &JObject) -> Vec<String> {
    let mut result = Vec::new();

    let size = match env.call_method(list, "size", "()I", &[]) {
        Ok(JValueGen::Int(n)) => n as usize,
        _ => return result,
    };

    for i in 0..size {
        let elem = env.call_method(list, "get", "(I)Ljava/lang/Object;", &[JValue::Int(i as i32)]);
        // 用 match+continue 扁平化作用域，避免 jstr 与 get_string 的临时 Result
        // 生命周期交叠（嵌套 if let 会导致 borrow checker 误判 jstr 被 over-keep）。
        let obj = match elem {
            Ok(JValueGen::Object(obj)) => obj,
            _ => continue,
        };
        let jstr: JString = obj.into();
        // 用独立块强制 JavaStr（借用 jstr）在块结束时立即释放，
        // 确保 jstr 的 borrow 在 jstr 本身被 drop 之前结束。
        let owned: Option<String> = {
            let res = env.get_string(&jstr);
            res.ok().map(|js| js.into())
        };
        if let Some(s) = owned {
            result.push(s);
        }
    }

    result
}

// =====================================================================
// 密码保险箱（u 键入口：u + 数字键选择密钥填充）
// 复用 ime_core::vault::VaultService；kdbx 文件在 filesDir/vault.kdbx。
// =====================================================================

static VAULT: OnceLock<std::sync::Mutex<VaultService>> = OnceLock::new();

fn vault_service() -> Option<&'static std::sync::Mutex<VaultService>> {
    VAULT.get()
}

/// Java: ImeCore.vaultInit(path: String): Boolean —— 设置 kdbx 文件路径（filesDir/vault.kdbx）
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_vaultInit(
    mut env: JNIEnv,
    _class: JClass,
    path: JString,
) -> jboolean {
    let path: String = env.get_string(&path).map(|s| s.into()).unwrap_or_default();
    if path.is_empty() {
        return jni::sys::JNI_FALSE;
    }
    let svc = VaultService::new(PathBuf::from(&path));
    match VAULT.set(std::sync::Mutex::new(svc)) {
        Ok(()) => {
            log::info!("[JNI] vaultInit: {}", path);
            jni::sys::JNI_TRUE
        }
        Err(_) => jni::sys::JNI_TRUE, // 已初始化（路径不变，直接可用）
    }
}

/// Java: ImeCore.vaultStatus(): String JSON {exists, unlocked, entry_count, group_count, path}
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_vaultStatus(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    let json = match vault_service() {
        Some(svc) => {
            let s = svc.lock().unwrap_or_else(|e| e.into_inner());
            let st = s.status();
            serde_json::json!({
                "exists": st.exists,
                "unlocked": st.unlocked,
                "entry_count": st.entry_count,
                "group_count": st.group_count,
                "path": s.path().display().to_string(),
            })
        }
        None => serde_json::json!({
            "exists": false, "unlocked": false, "entry_count": 0, "group_count": 0, "path": "",
        }),
    };
    let s = serde_json::to_string(&json).unwrap_or_else(|_| "{}".to_string());
    env.new_string(&s)
        .map(|x| x.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

/// Java: ImeCore.vaultCreate(password: String): Boolean
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_vaultCreate(
    mut env: JNIEnv,
    _class: JClass,
    password: JString,
) -> jboolean {
    let Some(svc) = vault_service() else {
        return jni::sys::JNI_FALSE;
    };
    let password: String = env.get_string(&password).map(|s| s.into()).unwrap_or_default();
    match svc.lock().unwrap_or_else(|e| e.into_inner()).create(&password) {
        Ok(()) => {
            log::info!("[JNI] vaultCreate ok");
            jni::sys::JNI_TRUE
        }
        Err(e) => {
            log::warn!("[JNI] vaultCreate: {}", e);
            jni::sys::JNI_FALSE
        }
    }
}

/// Java: ImeCore.vaultUnlock(password: String): Boolean
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_vaultUnlock(
    mut env: JNIEnv,
    _class: JClass,
    password: JString,
) -> jboolean {
    let Some(svc) = vault_service() else {
        return jni::sys::JNI_FALSE;
    };
    let password: String = env.get_string(&password).map(|s| s.into()).unwrap_or_default();
    match svc.lock().unwrap_or_else(|e| e.into_inner()).unlock(&password) {
        Ok(()) => {
            log::info!("[JNI] vaultUnlock ok");
            jni::sys::JNI_TRUE
        }
        Err(e) => {
            log::warn!("[JNI] vaultUnlock: {}", e);
            jni::sys::JNI_FALSE
        }
    }
}

/// Java: ImeCore.vaultLock(): Boolean
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_vaultLock(
    _env: JNIEnv,
    _class: JClass,
) -> jboolean {
    let Some(svc) = vault_service() else {
        return jni::sys::JNI_FALSE;
    };
    svc.lock().unwrap_or_else(|e| e.into_inner()).lock();
    jni::sys::JNI_TRUE
}

/// Java: ImeCore.vaultListEntries(): String JSON 数组 [{group_path, title, username, url}]
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_vaultListEntries(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    let json = match vault_service() {
        Some(svc) => {
            let s = svc.lock().unwrap_or_else(|e| e.into_inner());
            match s.with_ref(|v| v.list_entries().unwrap_or_default()) {
                Ok(entries) => serde_json::to_string(&entries).unwrap_or_else(|_| "[]".to_string()),
                Err(e) => {
                    log::warn!("[JNI] vaultListEntries: {}", e);
                    "[]".to_string()
                }
            }
        }
        None => "[]".to_string(),
    };
    env.new_string(&json)
        .map(|x| x.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

/// Java: ImeCore.vaultGetEntry(groupPath: String, title: String): String JSON
/// groupPath 为 JSON 数组字符串（如 "[\"工作\"]"）；返回含 password 的完整字段。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_ImeCore_vaultGetEntry(
    mut env: JNIEnv,
    _class: JClass,
    group_path: JString,
    title: JString,
) -> jstring {
    let group_path: Vec<String> = env
        .get_string(&group_path)
        .ok()
        .and_then(|s| {
            let owned: String = s.into();
            serde_json::from_str(&owned).ok()
        })
        .unwrap_or_default();
    let title: String = env.get_string(&title).map(|s| s.into()).unwrap_or_default();
    let json = match vault_service() {
        Some(svc) => {
            let s = svc.lock().unwrap_or_else(|e| e.into_inner());
            match s.with_ref(|v| v.get_entry(&group_path, &title)) {
                Ok(Ok(entry)) => serde_json::to_string(&entry).unwrap_or_else(|_| "{}".to_string()),
                Ok(Err(e)) => {
                    log::warn!("[JNI] vaultGetEntry({:?}, {}): {}", group_path, title, e);
                    "{}".to_string()
                }
                Err(e) => {
                    log::warn!("[JNI] vaultGetEntry({:?}, {}): {}", group_path, title, e);
                    "{}".to_string()
                }
            }
        }
        None => "{}".to_string(),
    };
    env.new_string(&json)
        .map(|x| x.into_raw())
        .unwrap_or(std::ptr::null_mut())
}
