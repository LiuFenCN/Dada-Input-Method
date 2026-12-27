//! 跨端互联（DADA3）同步模块
//! 局域网/互联网：mDNS + UDP 广播信标发现 + HTTP 直连同步
//! 能力：
//! - 剪贴板同步（文字 / 图片 / 文件），只广播给「已配对设备」，按时间戳+内容哈希去重；
//! - 口令配对：双端输入相同口令后自动完成一次配对，配对结果持久化；
//! - 已配对设备管理（增 / 删 / 持久化）；
//! - 主设备词库优先：主设备的词库/AI 学习数据作为权威源，从设备覆盖本地；
//! - 设备身份稳定（device_id / device_name / is_master 持久化到 dadasync.json）。

use crate::decoder::user_dict::UserDictEntry;
use log::info;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// AI 学习数据类型（词频 + 二元语法频率）
type AiStatsData = (HashMap<String, u32>, HashMap<String, HashMap<String, u32>>);

/// 同步消息类型
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum SyncMessage {
    ClipboardSync {
        text: String,
        timestamp: u64,
        device_id: String,
    },
    LexiconSync {
        entries: Vec<LexiconEntry>,
        timestamp: u64,
        device_id: String,
        /// 发送方是否主设备（主设备词库为权威源）
        is_master: bool,
    },
    AiStatsSync {
        word_freq: HashMap<String, u32>,
        bigram_freq: HashMap<String, HashMap<String, u32>>,
        device_id: String,
        is_master: bool,
    },
    DeviceInfo {
        device_id: String,
        device_name: String,
        device_type: String,
    },
    Ping,
    Pong,
}

/// 词库条目
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LexiconEntry {
    pub word: String,
    pub pinyin: String,
    pub weight: i32,
    pub last_modified: u64,
    pub device_id: String,
}

/// 词库/自学习同步请求（HTTP POST /sync/user_dict 的负载）。
/// `entries` 为对端 UserDict 的全量快照（双向对等合并），`hash` 为内容哈希用于去重。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserDictSyncReq {
    pub entries: Vec<UserDictEntry>,
    pub device_id: String,
    pub timestamp: u64,
    #[serde(default)]
    pub hash: String,
    /// 发送方 HTTP 同步端口（用于对端地址变化时刷新已配对记录；旧版为空）
    #[serde(default)]
    pub port: u16,
}

/// 设备信息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub device_id: String,
    pub device_name: String,
    pub device_type: DeviceType,
    pub addr: String,
    pub port: u16,
}

/// 已配对设备（持久化）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairedDevice {
    pub device_id: String,
    pub device_name: String,
    pub device_type: DeviceType,
    pub addr: String,
    pub port: u16,
    /// 对方是否主设备
    pub is_master: bool,
    pub paired_at: u64,
    /// 配对时确认的口令（对端配对码；旧数据无此字段时为空串）
    #[serde(default)]
    pub pairing_code: String,
}

/// 待用户确认的配对请求（蓝牙式：收到对端请求后需本机用户接受才完成配对）。
/// 发起方 POST /sync/pair → 目标端校验口令并挂起此请求 → 用户接受/拒绝后回传结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairRequest {
    /// 发起方（对端）设备 id
    pub device_id: String,
    /// 发起方（对端）设备名
    pub device_name: String,
    /// 发起方（对端）设备类型
    pub device_type: DeviceType,
    /// 发起方（对端）地址（用于回传接受/拒绝结果）
    pub addr: String,
    /// 发起方（对端）HTTP 端口
    pub port: u16,
    /// 发起方（对端）是否主设备
    pub is_master: bool,
    /// 发起方输入的口令（应等于本机当前配对码）
    pub code: String,
    /// 收到时间（秒）
    pub received_at: u64,
}

/// 发起配对的一次结果（供 UI 提示）
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum PairOutcome {
    /// 请求已送达目标端，正在等待对方用户确认
    Pending,
    /// 已完成配对
    Paired,
    /// 被拒绝 / 口令不符 / 无法连接
    Rejected,
}

/// 最近一次配对结果（发起方轮询 status 获取，用于提示"对方已接受/拒绝"）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairResult {
    /// 对端设备名
    pub device_name: String,
    /// 是否接受
    pub accepted: bool,
    /// 结果时间（秒）
    pub at: u64,
}

/// 收到的图片/文件负载
#[derive(Debug, Clone, Default)]
pub struct PayloadItem {
    pub kind: String, // "image" | "file"
    pub name: String,
    pub mime: String,
    pub data: Vec<u8>,
    pub timestamp: u64,
    pub device_id: String,
}

/// 设备类型
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum DeviceType {
    Windows,
    Android,
    Other,
}

impl std::fmt::Display for DeviceType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DeviceType::Windows => write!(f, "Windows"),
            DeviceType::Android => write!(f, "Android"),
            DeviceType::Other => write!(f, "Other"),
        }
    }
}

/// mDNS 服务类型
pub const MDNS_SERVICE_TYPE: &str = "_dadashurufa._tcp.local.";

/// UDP 广播信标端口（发现/配对兜底，Android 上 mDNS 可能失效）
pub const BEACON_PORT: u16 = 13460;
/// 信标帧头
pub const BEACON_MAGIC: &str = "DADA3|";

pub(crate) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 生成 6 位数字配对码（基于时间戳的 xorshift，无需额外依赖）。
fn gen_pairing_code() -> String {
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0) as u64;
    let mut v = seed ^ 0x9E37_79B9_7F4A_7C15;
    v ^= v >> 30;
    v = v.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    v ^= v >> 27;
    v = v.wrapping_mul(0x94D0_49BB_1331_11EB);
    v ^= v >> 31;
    format!("{:06}", v % 1_000_000)
}

/// 持久化状态（device_id 稳定 / 设备名 / 主设备标志 / 本机配对码 / 已配对设备）
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistState {
    device_id: String,
    device_name: String,
    is_master: bool,
    paired: Vec<PairedDevice>,
    /// 本机自动生成的配对码（持久化，用于界面展示与一键配对）
    #[serde(default)]
    pairing_code: String,
}

impl PersistState {
    /// id_seed：稳定设备标识种子（如 Android 的 ANDROID_ID）。重装应用后 dadasync.json
    /// 丢失时，用种子派生同样的 device_id，避免「更新/重装后设备匹配失效」。
    fn default(device_name: &str, device_type: &DeviceType, id_seed: Option<&str>) -> Self {
        let id = match id_seed {
            Some(seed) if !seed.is_empty() => format!(
                "dada-{}-{}",
                seed.chars().take(8).collect::<String>(),
                device_type.to_string().to_lowercase()
            ),
            _ => format!(
                "{}-{}",
                uuid::Uuid::new_v4().to_string().split('-').next().unwrap_or("unknown"),
                device_type.to_string().to_lowercase()
            ),
        };
        Self {
            device_id: id,
            device_name: device_name.to_string(),
            is_master: false,
            paired: Vec::new(),
            pairing_code: gen_pairing_code(),
        }
    }

    /// 从持久化文件载入；不存在或损坏则生成新状态并落盘
    fn load(persist_dir: &str, device_name: &str, device_type: &DeviceType,
            id_seed: Option<&str>) -> Self {
        let path = PathBuf::from(persist_dir).join("dadasync.json");
        if let Ok(content) = std::fs::read_to_string(&path) {
            if let Ok(mut s) = serde_json::from_str::<PersistState>(&content) {
                if !s.device_id.is_empty() {
                    // 旧版本无配对码字段：自动补一个并落盘
                    let mut dirty = false;
                    if s.pairing_code.is_empty() {
                        s.pairing_code = gen_pairing_code();
                        dirty = true;
                    }
                    // 旧版本只存「输入法名+端」占位（DadaIME-Windows 等），配对列表里分不清是谁：
                    // 仅在仍是占位/空名时迁到新的默认名（用户名@计算机名 / 手机型号），不覆盖用户自定义名称。
                    let legacy = matches!(
                        s.device_name.trim(),
                        "" | "DadaIME-Windows" | "DadaIME-Linux" | "DadaIME-Android" | "Dadashurufa-Android"
                    );
                    if legacy && !device_name.trim().is_empty() && s.device_name != device_name {
                        s.device_name = device_name.to_string();
                        dirty = true;
                    }
                    if dirty {
                        s.save(&path);
                    }
                    return s;
                }
            }
        }
        let s = Self::default(device_name, device_type, id_seed);
        s.save(&path);
        s
    }

    fn save(&self, path: &PathBuf) {
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let dir = path.parent().unwrap_or(std::path::Path::new("."));
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(path, json);
        }
    }
}

/// 桌面端默认可识别设备名：`计算机用户名@主机名`（如 `liu@DESKTOP-ABC`）。
/// 旧版固定 `DadaIME-Windows` 在配对列表里分不清是哪台机器。
pub fn default_desktop_device_name() -> String {
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_default();
    let host = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .or_else(|_| std::fs::read_to_string("/etc/hostname").map(|s| s.trim().to_string()))
        .unwrap_or_default();
    match (user.trim(), host.trim()) {
        ("", "") => "DadaIME-PC".to_string(),
        (u, "") => u.to_string(),
        ("", h) => h.to_string(),
        (u, h) => format!("{}@{}", u, h),
    }
}

/// 同步服务
pub struct SyncService {
    /// mDNS/信标临时发现的设备（仅展示，不参与同步）
    devices: Arc<Mutex<HashMap<String, DeviceInfo>>>,
    lexicon: Arc<Mutex<Vec<LexiconEntry>>>,
    device_id: String,
    device_name: Arc<Mutex<String>>,
    device_type: DeviceType,
    ws_port: u16,
    /// HTTP 同步端口（mDNS/信标广播此端口；同步数据走 HTTP）
    http_port: u16,
    /// 持久化文件路径（dadasync.json）
    persist_path: PathBuf,
    /// 已配对设备（持久化，同步只发给这些设备）
    paired: Arc<Mutex<HashMap<String, PairedDevice>>>,
    /// 本机是否主设备（主设备词库为权威源）
    is_master: Arc<AtomicBool>,
    /// 配对口令（设置后进入配对模式；None 表示不在配对模式）
    pairing_code: Arc<Mutex<Option<String>>>,
    /// 本机自动生成的配对码（持久化，用于界面展示与一键配对）
    my_code: Arc<Mutex<String>>,
    /// 收到的剪贴板内容（供其他模块读取）
    pub clipboard_rx: Arc<Mutex<Option<(String, u64)>>>,
    /// 收到的 AI 学习数据（供 AI 模块合并）
    pub ai_stats_rx: Arc<Mutex<Option<AiStatsData>>>,
    /// 收到的图片/文件负载
    pub payload_rx: Arc<Mutex<Option<PayloadItem>>>,
    /// 收到的词库/自学习快照队列（对端全量 entries + 内容哈希），供各端合并进本地 UserDict。
    /// 使用 FIFO 队列而非单槽：多台已配对设备同时推送时不会互相覆盖丢快照。
    pub user_dict_rx: Arc<Mutex<std::collections::VecDeque<(Vec<UserDictEntry>, String)>>>,
    /// 最近一次广播的剪贴板内容哈希（去重，避免重复广播）
    last_clipboard_hash: Arc<Mutex<String>>,
    /// 最近一次广播的词库快照哈希（去重，避免重复广播同一快照）
    last_user_dict_hash: Arc<Mutex<String>>,
    /// 待用户确认的配对请求（蓝牙式：收到对端请求后挂起，等本机用户接受/拒绝）
    pending_requests: Arc<Mutex<Vec<PairRequest>>>,
    /// 最近一次配对结果（发起方轮询 status 取走，用于提示"对方已接受/拒绝"）
    last_pair_result: Arc<Mutex<Option<PairResult>>>,
    /// 最近一次词库同步时间（秒，0=从未同步；用于配对页展示）
    last_user_dict_sync_at: Arc<Mutex<u64>>,
}

impl SyncService {
    pub fn new(device_name: &str, device_type: DeviceType, ws_port: u16, persist_dir: &str) -> Self {
        Self::new_with_seed(device_name, device_type, ws_port, persist_dir, None)
    }

    /// 带稳定 id 种子创建（Android 传 ANDROID_ID；win 传 None 保持随机 UUID）
    pub fn new_with_seed(device_name: &str, device_type: DeviceType, ws_port: u16,
                         persist_dir: &str, id_seed: Option<&str>) -> Self {
        let state = PersistState::load(persist_dir, device_name, &device_type, id_seed);
        let is_master = state.is_master;
        let paired: HashMap<String, PairedDevice> = state
            .paired
            .into_iter()
            .map(|p| (p.device_id.clone(), p))
            .collect();
        info!(
            "[SYNC] 载入持久化: id={} name={} is_master={} paired={}",
            state.device_id,
            state.device_name,
            is_master,
            paired.len()
        );

        Self {
            devices: Arc::new(Mutex::new(HashMap::new())),
            lexicon: Arc::new(Mutex::new(Vec::new())),
            device_id: state.device_id,
            device_name: Arc::new(Mutex::new(state.device_name)),
            device_type,
            ws_port,
            http_port: ws_port,
            persist_path: PathBuf::from(persist_dir).join("dadasync.json"),
            paired: Arc::new(Mutex::new(paired)),
            is_master: Arc::new(AtomicBool::new(is_master)),
            pairing_code: Arc::new(Mutex::new(None)),
            my_code: Arc::new(Mutex::new(state.pairing_code.clone())),
            clipboard_rx: Arc::new(Mutex::new(None)),
            ai_stats_rx: Arc::new(Mutex::new(None)),
            payload_rx: Arc::new(Mutex::new(None)),
            user_dict_rx: Arc::new(Mutex::new(std::collections::VecDeque::new())),
            last_clipboard_hash: Arc::new(Mutex::new(String::new())),
            last_user_dict_hash: Arc::new(Mutex::new(String::new())),
            pending_requests: Arc::new(Mutex::new(Vec::new())),
            last_pair_result: Arc::new(Mutex::new(None)),
            last_user_dict_sync_at: Arc::new(Mutex::new(0)),
        }
    }

    /// 设置 HTTP 同步端口（mDNS/信标会广播此端口，供其他设备 POST 同步数据）
    pub fn set_http_port(&mut self, port: u16) {
        self.http_port = port;
    }

    pub fn http_port(&self) -> u16 {
        self.http_port
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    pub fn device_name(&self) -> String {
        self.device_name.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn device_type(&self) -> &DeviceType {
        &self.device_type
    }

    /// 修改设备名（持久化）
    pub fn set_device_name(&self, name: &str) {
        if name.is_empty() {
            return;
        }
        *self.device_name.lock().unwrap_or_else(|e| e.into_inner()) = name.to_string();
        self.save_persist();
    }

    pub fn ws_port(&self) -> u16 {
        self.ws_port
    }

    /// 持久化当前状态到 dadasync.json
    fn save_persist(&self) {
        let state = PersistState {
            device_id: self.device_id.clone(),
            device_name: self.device_name(),
            is_master: self.is_master.load(Ordering::Relaxed),
            paired: self.paired.lock().map(|p| p.values().cloned().collect()).unwrap_or_default(),
            pairing_code: self.my_code.lock().map(|c| c.clone()).unwrap_or_default(),
        };
        state.save(&self.persist_path);
    }

    // ---------------- 主设备 ----------------

    /// 设置/取消本机为主设备（持久化）
    pub fn set_master(&self, master: bool) {
        self.is_master.store(master, Ordering::Relaxed);
        self.save_persist();
        info!("[SYNC] 主设备标志设为: {}", master);
    }

    pub fn is_master(&self) -> bool {
        self.is_master.load(Ordering::Relaxed)
    }

    // ---------------- 配对 ----------------

    /// 设置配对口令并进入配对模式；空字符串则退出配对模式。
    /// 口令过短（<4）返回 false。
    pub fn set_pairing_code(&self, code: &str) -> bool {
        if code.is_empty() {
            *self.pairing_code.lock().unwrap_or_else(|e| e.into_inner()) = None;
            // 退出配对模式时清空发现列表与待确认请求，避免界面残留过期结果/退出后仍可接受旧请求
            self.devices.lock().unwrap_or_else(|e| e.into_inner()).clear();
            self.pending_requests.lock().unwrap_or_else(|e| e.into_inner()).clear();
            info!("[SYNC] 退出配对模式，清空发现列表与待确认请求");
            return true;
        }
        if code.trim().len() < 4 {
            return false;
        }
        *self.pairing_code.lock().unwrap_or_else(|e| e.into_inner()) = Some(code.trim().to_string());
        info!("[SYNC] 进入配对模式");
        true
    }

    /// 当前是否处于配对模式（已设置口令）
    pub fn in_pairing_mode(&self) -> bool {
        self.pairing_code.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    /// 本机自动生成的配对码（持久化，供界面展示）
    pub fn my_pairing_code(&self) -> String {
        self.my_code.lock().map(|c| c.clone()).unwrap_or_default()
    }

    /// 重新生成本机配对码并持久化，返回新码。
    /// 若正处于配对模式则同时更新当前配对口令。
    pub fn reset_my_pairing_code(&self) -> String {
        let code = gen_pairing_code();
        *self.my_code.lock().unwrap_or_else(|e| e.into_inner()) = code.clone();
        // 若正在配对，同步更新当前口令，保证界面显示与配对一致
        let mut pc = self.pairing_code.lock().unwrap_or_else(|e| e.into_inner());
        if pc.is_some() {
            *pc = Some(code.clone());
        }
        drop(pc);
        self.save_persist();
        info!("[SYNC] 重新生成配对码: {}", code);
        code
    }

    /// 用本机自动生成的配对码进入配对模式（无需手动输入，供一键配对）。
    pub fn enter_pairing_with_own(&self) -> bool {
        let code = self.my_pairing_code();
        self.set_pairing_code(&code)
    }

    /// 收到对端发来的配对请求（POST /sync/pair）：校验口令。
    /// - 口令一致 → 挂起为「待确认请求」（蓝牙式：需本机用户接受才完成配对），返回 Some。
    /// - 口令不一致 / 未在配对模式 → 返回 None（发起方收到 403）。
    pub fn handle_pair_request(&self, code: &str, peer: PairedDevice) -> Option<()> {
        let expected = self.pairing_code.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if expected.as_deref() != Some(code) {
            info!("[SYNC] 配对请求拒绝：口令不一致 from {}", peer.device_name);
            return None;
        }
        let req = PairRequest {
            device_id: peer.device_id.clone(),
            device_name: peer.device_name.clone(),
            device_type: peer.device_type.clone(),
            addr: peer.addr.clone(),
            port: peer.port,
            is_master: peer.is_master,
            code: code.to_string(),
            received_at: now_secs(),
        };
        {
            let mut pending = self.pending_requests.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = pending.iter_mut().find(|p| p.device_id == req.device_id) {
                *existing = req;
            } else {
                pending.push(req);
            }
        }
        info!(
            "[SYNC] 收到配对请求并挂起等待确认: {} ({}) code_ok",
            peer.device_name, peer.device_id
        );
        Some(())
    }

    /// 待确认配对请求列表（UI 轮询 status 获取；超时 120s 自动清理）。
    pub fn get_pending_requests(&self) -> Vec<PairRequest> {
        // 非配对模式下不接受任何配对确认（旧请求即使残留也不展示、不可接受）
        if !self.in_pairing_mode() {
            return Vec::new();
        }
        let now = now_secs();
        let mut pending = self.pending_requests.lock().unwrap_or_else(|e| e.into_inner());
        pending.retain(|p| now.saturating_sub(p.received_at) < 120);
        pending.clone()
    }

    /// 本地接受配对请求（同步）：把对端加入已配对 + 退出配对模式。
    /// 网络回传（向发起方发送 accepted=true）由调用方另行 send_pair_response。
    pub fn accept_pair_local(&self, req: &PairRequest) -> bool {
        {
            let mut pending = self.pending_requests.lock().unwrap_or_else(|e| e.into_inner());
            pending.retain(|p| p.device_id != req.device_id);
        }
        let peer = PairedDevice {
            device_id: req.device_id.clone(),
            device_name: req.device_name.clone(),
            device_type: req.device_type.clone(),
            addr: req.addr.clone(),
            port: req.port,
            is_master: req.is_master,
            paired_at: now_secs(),
            pairing_code: req.code.clone(),
        };
        self.add_paired(peer);
        if self.in_pairing_mode() {
            self.set_pairing_code("");
        }
        info!("[SYNC] 已接受配对请求: {}", req.device_name);
        true
    }

    /// 本地拒绝配对请求（同步）：仅移除待确认请求，不加入已配对。
    pub fn reject_pair_local(&self, req: &PairRequest) -> bool {
        let mut pending = self.pending_requests.lock().unwrap_or_else(|e| e.into_inner());
        let before = pending.len();
        pending.retain(|p| p.device_id != req.device_id);
        info!("[SYNC] 已拒绝配对请求: {} (removed {})", req.device_name, before - pending.len());
        true
    }

    /// 向发起方回传配对结果（accepted=true/false）。
    /// 由「被配对方」在接受/拒绝后调用，让发起方完成/终止配对。
    pub async fn send_pair_response(&self, req: &PairRequest, accepted: bool) -> bool {
        if req.addr.is_empty() || req.port == 0 {
            return false;
        }
        let body = serde_json::json!({
            "device_id": self.device_id,
            "device_name": self.device_name(),
            "device_type": self.device_type.to_string(),
            "port": self.http_port,
            "is_master": self.is_master.load(Ordering::Relaxed),
            // 【哒哒输入法】回传配对结果时带上配对码，避免发起方把本设备记为「旧版配对」
            "code": req.code,
            "accepted": accepted,
        });
        let (host, real_port) = crate::bt_rfcomm::resolve_endpoint(&req.addr, req.port);
        if real_port == 0 {
            log::warn!("[SYNC] 回传配对结果失败: 蓝牙隧道未建立 {}", req.addr);
            return false;
        }
        let url = format!("http://{}:{}/sync/pair_response", host, real_port);
        let client = match reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(8))
            .build()
        {
            Ok(c) => c,
            Err(_) => return false,
        };
        let mut rb = client.post(&url).json(&body);
        if crate::bt_rfcomm::is_bt_addr(&req.addr) {
            if let Some(local) = crate::bt_rfcomm::local_mac() {
                rb = rb.header(crate::bt_rfcomm::BT_ADDR_HEADER, local);
            }
        }
        match rb.send().await {
            Ok(resp) => resp.status().is_success(),
            Err(e) => {
                info!("[SYNC] 回传配对结果失败: {} ({})", e, url);
                false
            }
        }
    }

    /// 主动向指定设备发起配对（POST /sync/pair）。
    /// 蓝牙式：目标端校验口令后挂起请求（Pending），等对方用户确认后才完成。
    /// - Pending：请求已送达，等待对方用户确认；
    /// - Paired：对方立即完成（兼容旧版直连配对）；
    /// - Rejected：口令不符 / 无法连接 / 对方拒绝。
    pub async fn pair_to(&self, addr: &str, port: u16, code: &str) -> PairOutcome {
        let body = serde_json::json!({
            "code": code,
            "device_id": self.device_id,
            "device_name": self.device_name(),
            "device_type": self.device_type.to_string(),
            "port": self.http_port,
            "is_master": self.is_master.load(Ordering::Relaxed),
        });
        let (host, real_port) = crate::bt_rfcomm::resolve_endpoint(addr, port);
        if real_port == 0 {
            log::warn!("[SYNC] 蓝牙隧道未建立: {}", addr);
            return PairOutcome::Rejected;
        }
        let url = format!("http://{}:{}/sync/pair", host, real_port);
        let client = match reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()
        {
            Ok(c) => c,
            Err(_) => return PairOutcome::Rejected,
        };
        let mut rb = client.post(&url).json(&body);
        if crate::bt_rfcomm::is_bt_addr(addr) {
            if let Some(local) = crate::bt_rfcomm::local_mac() {
                rb = rb.header(crate::bt_rfcomm::BT_ADDR_HEADER, local);
            }
        }
        match rb.send().await {
            Ok(resp) => {
                if !resp.status().is_success() {
                    info!("[SYNC] 配对请求被拒绝 ({})", resp.status());
                    return PairOutcome::Rejected;
                }
                if let Ok(remote) = resp.json::<serde_json::Value>().await {
                    // 新版目标端：请求已挂起，等待对方用户确认
                    if remote.get("status").and_then(|v| v.as_str()) == Some("pending") {
                        info!("[SYNC] 配对请求已送达，等待对方确认: {}", remote.get("device_name").and_then(|v| v.as_str()).unwrap_or(""));
                        return PairOutcome::Pending;
                    }
                    // 兼容旧版目标端：直接完成配对
                    let peer = PairedDevice {
                        device_id: remote.get("device_id").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                        device_name: remote.get("device_name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                        device_type: match remote.get("device_type").and_then(|v| v.as_str()).unwrap_or("") {
                            "Windows" => DeviceType::Windows,
                            "Android" => DeviceType::Android,
                            _ => DeviceType::Other,
                        },
                        addr: addr.to_string(),
                        port: remote.get("port").and_then(|v| v.as_u64()).unwrap_or(self.http_port as u64) as u16,
                        is_master: remote.get("is_master").and_then(|v| v.as_bool()).unwrap_or(false),
                        paired_at: now_secs(),
                        pairing_code: code.to_string(),
                    };
                    if !peer.device_id.is_empty() {
                        self.add_paired(peer);
                        if self.in_pairing_mode() {
                            self.set_pairing_code("");
                        }
                        return PairOutcome::Paired;
                    }
                }
                PairOutcome::Pending
            }
            Err(e) => {
                info!("[SYNC] 配对请求失败: {}", e);
                PairOutcome::Rejected
            }
        }
    }

    /// 收到对端回传的配对结果（POST /sync/pair_response，由被配对方在接受/拒绝后调用）。
    /// accepted=true → 把对端加入已配对并退出配对模式；随后记录 last_pair_result 供 UI 提示。
    pub fn handle_pair_response(
        &self,
        device_id: &str,
        device_name: &str,
        device_type: DeviceType,
        addr: &str,
        port: u16,
        is_master: bool,
        code: &str,
        accepted: bool,
    ) -> bool {
        if accepted {
            let peer = PairedDevice {
                device_id: device_id.to_string(),
                device_name: device_name.to_string(),
                device_type,
                addr: addr.to_string(),
                port,
                is_master,
                paired_at: now_secs(),
                // 【哒哒输入法】保存对端配对码，避免显示「旧版配对」
                pairing_code: code.to_string(),
            };
            if !peer.device_id.is_empty() {
                self.add_paired(peer);
            }
            if self.in_pairing_mode() {
                self.set_pairing_code("");
            }
            info!("[SYNC] 对方已接受配对: {}", device_name);
        } else {
            info!("[SYNC] 对方已拒绝配对: {}", device_name);
        }
        *self.last_pair_result.lock().unwrap_or_else(|e| e.into_inner()) = Some(PairResult {
            device_name: device_name.to_string(),
            accepted,
            at: now_secs(),
        });
        true
    }

    /// 取走最近一次配对结果（UI 轮询 status 消费一次后清空）。
    pub fn take_pair_result(&self) -> Option<PairResult> {
        self.last_pair_result.lock().ok().and_then(|mut r| r.take())
    }

    /// 把对端加入已配对列表并持久化（幂等）。
    /// 无论是否已存在都落盘：重新配对可能覆盖旧记录（如旧版保存的空 pairing_code，
    /// 不覆盖则磁盘上仍是「旧版配对」，重启后界面继续显示旧版配对）。
    /// 【哒哒输入法】去重增强：同一设备（同名同类型）在重装/更新后 device_id 会变化
    /// （安卓端重装后 UUID 重新生成），若只按 device_id 去重会残留旧条目，导致
    /// 「同一台设备出现两条」。这里在插入前清理「同名同类型但 id 不同」的旧条目，
    /// 使重新配对表现为「更新设备信息」而非「新增设备」。
    pub fn add_paired(&self, peer: PairedDevice) {
        let name = peer.device_name.clone();
        let is_new = {
            let mut paired = self.paired.lock().unwrap_or_else(|e| e.into_inner());
            let existed = paired.contains_key(&peer.device_id);
            // 清理同名同类型的旧 id 条目（安卓重装后 id 变化时替换而非追加）
            if !existed {
                let new_id = peer.device_id.clone();
                let new_name = peer.device_name.clone();
                let new_ty = peer.device_type.clone();
                paired.retain(|id, p| {
                    id == &new_id || !(p.device_name == new_name && p.device_type == new_ty)
                });
            }
            paired.insert(peer.device_id.clone(), peer);
            !existed
        };
        // 新增配对设备后清空广播去重记录：下一轮立即把本机词库/剪贴板状态同步给新设备
        if is_new {
            if let Ok(mut h) = self.last_user_dict_hash.lock() {
                h.clear();
            }
            if let Ok(mut h) = self.last_clipboard_hash.lock() {
                h.clear();
            }
        }
        self.save_persist();
        info!("[SYNC] 已配对设备保存: {} (is_new={})", name, is_new);
    }

    /// 移除已配对设备（取消配对）
    pub fn remove_paired(&self, device_id: &str) -> bool {
        let removed = self.paired.lock().unwrap_or_else(|e| e.into_inner()).remove(device_id).is_some();
        if removed {
            info!("[SYNC] 移除已配对设备: {}", device_id);
            self.save_persist();
        }
        removed
    }

    /// 移除已配对设备，并返回被移除设备信息（供调用方通知对端同步取消配对）。
    pub fn remove_paired_with_info(&self, device_id: &str) -> Option<PairedDevice> {
        let peer = self.paired.lock().unwrap_or_else(|e| e.into_inner()).remove(device_id);
        if peer.is_some() {
            info!("[SYNC] 移除已配对设备: {}", device_id);
            self.save_persist();
        }
        peer
    }

    /// 通知对端自动移除本机（单方取消配对时，对端也同步移除，保证两端配对列表一致）。
    /// 对端收到 /sync/remove_paired 携带 peer_triggered=true 后移除本机记录且不再回发。
    pub async fn notify_unpaired(&self, peer: &PairedDevice) {
        if peer.addr.is_empty() || peer.port == 0 {
            return;
        }
        let (host, real_port) = crate::bt_rfcomm::resolve_endpoint(&peer.addr, peer.port);
        if real_port == 0 {
            return;
        }
        let url = format!("http://{}:{}/sync/remove_paired", host, real_port);
        let body = serde_json::json!({
            "device_id": self.device_id,
            "peer_triggered": true,
        });
        let client = match reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(8))
            .build()
        {
            Ok(c) => c,
            Err(_) => return,
        };
        let mut rb = client.post(&url).json(&body);
        if crate::bt_rfcomm::is_bt_addr(&peer.addr) {
            if let Some(local) = crate::bt_rfcomm::local_mac() {
                rb = rb.header(crate::bt_rfcomm::BT_ADDR_HEADER, local);
            }
        }
        match rb.send().await {
            Ok(resp) => {
                if !resp.status().is_success() {
                    log::warn!("[SYNC] 通知对端移除配对非成功状态: {} ({})", resp.status(), url);
                }
            }
            Err(e) => log::warn!("[SYNC] 通知对端移除配对失败: {} ({})", e, url),
        }
    }

    /// 获取已配对设备列表
    pub fn get_paired(&self) -> Vec<PairedDevice> {
        self.paired
            .lock()
            .map(|p| p.values().cloned().collect())
            .unwrap_or_default()
    }

    /// 判断某设备是否已配对
    pub fn is_paired(&self, device_id: &str) -> bool {
        self.paired.lock().map(|p| p.contains_key(device_id)).unwrap_or(false)
    }

    /// 主动向指定地址发起配对（POST /sync/pair）。
    /// 蓝牙式流程：目标端挂起请求等待用户确认（Pending）或立即完成（Paired）。
    #[allow(dead_code)]
    pub async fn pair_with(&self, addr: &str, port: u16, code: &str) -> PairOutcome {
        self.pair_to(addr, port, code).await
    }

    /// 本机设备信息（用于配对响应 / 广播）
    fn device_info(&self) -> DeviceInfo {
        DeviceInfo {
            device_id: self.device_id.clone(),
            device_name: self.device_name(),
            device_type: self.device_type.clone(),
            addr: String::new(),
            port: self.http_port,
        }
    }

    // ---------------- 启动（mDNS + UDP 信标） ----------------

    /// 启动 mDNS 服务注册 + 设备发现
    pub fn start_mdns(&self) -> Result<(), String> {
        let mdns = mdns_sd::ServiceDaemon::new()
            .map_err(|e| format!("mDNS daemon 创建失败: {}", e))?;

        let local_ip = get_local_ip();
        info!("[SYNC] 本机 IP: {}", local_ip);

        let host_name = format!("{}.local.", self.device_id);
        let properties = HashMap::from([
            ("device_name".to_string(), self.device_name()),
            ("device_type".to_string(), self.device_type.to_string()),
            ("http_port".to_string(), self.http_port.to_string()),
        ]);

        let service = mdns_sd::ServiceInfo::new(
            MDNS_SERVICE_TYPE,
            &self.device_id,
            &host_name,
            &local_ip,
            self.http_port,
            Some(properties),
        )
        .map_err(|e| format!("mDNS ServiceInfo 创建失败: {}", e))?;

        mdns.register(service)
            .map_err(|e| format!("mDNS 注册失败: {}", e))?;

        info!(
            "[SYNC] mDNS 服务已注册: {} 端口 {} (http sync)",
            MDNS_SERVICE_TYPE, self.http_port
        );

        let receiver = mdns
            .browse(MDNS_SERVICE_TYPE)
            .map_err(|e| format!("mDNS browse 失败: {}", e))?;

        let devices = self.devices.clone();
        let self_id = self.device_id.clone();
        let pairing_code = self.pairing_code.clone();

        std::thread::spawn(move || {
            while let Ok(event) = receiver.recv() {
                match event {
                    mdns_sd::ServiceEvent::ServiceResolved(info) => {
                        // 仅进入配对模式才记录发现（未点「开始配对」前设备列表保持为空）
                        if pairing_code.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
                            continue;
                        }
                        // 与 UDP 信标一致：取服务实例名作为 device_id（去除服务类型后缀），
                        // 避免 mDNS 全名与信标 peer_id 不一致导致同一设备重复显示。
                        let fullname = info.get_fullname().to_string();
                        let id = fullname
                            .strip_suffix(MDNS_SERVICE_TYPE)
                            .map(|s| s.trim_end_matches('.').to_string())
                            .unwrap_or_else(|| fullname.clone());
                        if id.contains(&self_id) {
                            continue; // 跳过自己
                        }
                        let addr = info
                            .get_addresses()
                            .iter()
                            .next()
                            .map(|a| a.to_string())
                            .unwrap_or_default();
                        let props = info.get_properties();
                        let name = props
                            .get("device_name")
                            .map(|v| v.clone())
                            .unwrap_or_else(|| "Unknown".to_string());
                        let dtype_str = props
                            .get("device_type")
                            .map(|v| v.clone())
                            .unwrap_or_else(|| "Other".to_string());
                        let port = props
                            .get("http_port")
                            .and_then(|v| v.parse::<u16>().ok())
                            .unwrap_or_else(|| info.get_port());
                        let dtype = match dtype_str.as_str() {
                            "Windows" => DeviceType::Windows,
                            "Android" => DeviceType::Android,
                            _ => DeviceType::Other,
                        };
                        let dev = DeviceInfo {
                            device_id: id.clone(),
                            device_name: name,
                            device_type: dtype,
                            addr,
                            port,
                        };
                        info!("[SYNC] mDNS 发现设备: {} ({})", dev.device_name, dev.addr);
                        if let Ok(mut devs) = devices.lock() {
                            devs.insert(id.clone(), dev);
                        }
                    }
                    mdns_sd::ServiceEvent::ServiceRemoved(_, fullname) => {
                        let fullname = fullname.to_string();
                        // 与 Resolved 一致：用实例名（去除类型后缀）作为键移除
                        let id = fullname
                            .strip_suffix(MDNS_SERVICE_TYPE)
                            .map(|s| s.trim_end_matches('.').to_string())
                            .unwrap_or_else(|| fullname.clone());
                        if let Ok(mut devs) = devices.lock() {
                            devs.remove(&id);
                        }
                    }
                    _ => {}
                }
            }
        });

        std::mem::forget(mdns);
        Ok(())
    }

    /// 启动 UDP 广播信标（发现兜底，Android 上 mDNS 可能失效）。
    /// 发送线程每 3 秒广播 DADA3|id|name|type|port|pairing；
    /// 监听线程把收到的对端信标写入「已发现设备」列表（供设置页展示与配对）。
    /// 配对由设置页显式触发（见 pair_with_all_discovered）。
    pub fn start_beacon(&self) -> Result<(), String> {
        let self_id = self.device_id.clone();
        let device_type = self.device_type.to_string();
        let http_port = self.http_port;
        let pairing_code = self.pairing_code.clone();
        let devices = self.devices.clone();

        // 监听线程需在发送线程 move 之前克隆 self_id
        let listen_self_id = self_id.clone();
        // 监听线程也需要独立的 pairing_code 引用（发送线程已 move 一个）
        let listen_pairing = pairing_code.clone();
        // 发送线程：动态读取设备名（改名后无需重启即可在信标中生效）
        let send_name = self.device_name.clone();
        std::thread::spawn(move || {
            let sock = match std::net::UdpSocket::bind("0.0.0.0:0") {
                Ok(s) => s,
                Err(e) => {
                    info!("[SYNC] 信标发送 socket 创建失败: {}", e);
                    return;
                }
            };
            if let Err(e) = sock.set_broadcast(true) {
                info!("[SYNC] 信标 set_broadcast 失败: {}", e);
                return;
            }
            // 多网卡主机（如 Windows 同时挂 VPN/以太网/WLAN）向 255.255.255.255 广播
            // 只会走默认路由接口，导致同网段设备收不到。因此对每个非回环 IPv4 网卡
            // 额外向其定向广播地址发送，保证所有接口所在子网都能发现本机。
            let mut targets = vec!["255.255.255.255".to_string()];
            if let Ok(ifs) = if_addrs::get_if_addrs() {
                for ifa in ifs {
                    if ifa.is_loopback() {
                        continue;
                    }
                    if let if_addrs::IfAddr::V4(v4info) = &ifa.addr {
                        let ip = v4info.ip;
                        let mask = v4info.netmask;
                        let bcast = v4info.broadcast.unwrap_or_else(|| {
                            // 无 broadcast 字段时按 ip | (~netmask) 计算定向广播
                            std::net::Ipv4Addr::from(u32::from(ip) | !u32::from(mask))
                        });
                        if !targets.contains(&bcast.to_string()) {
                            targets.push(bcast.to_string());
                            info!("[SYNC] 信标目标网卡 {} ({}/{}) bcast={}",
                                ifa.name, ip, mask, bcast);
                        }
                    }
                }
            }
            loop {
                // 仅进入配对模式才广播信标，避免对端未点「开始配对」就发现本机
                if pairing_code.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    continue;
                }
                let cur_name = send_name
                    .lock()
                    .map(|n| n.replace('|', " "))
                    .unwrap_or_else(|e| e.into_inner().replace('|', " "));
                let msg = format!(
                    "{}{}|{}|{}|{}|1",
                    BEACON_MAGIC,
                    self_id,
                    cur_name,
                    device_type,
                    http_port
                );
                for target in &targets {
                    let _ = sock.send_to(msg.as_bytes(), (target.as_str(), BEACON_PORT));
                }
                std::thread::sleep(std::time::Duration::from_secs(3));
            }
        });

        // 监听线程（仅做设备发现）
        std::thread::spawn(move || {
            let sock = match std::net::UdpSocket::bind(format!("0.0.0.0:{}", BEACON_PORT)) {
                Ok(s) => s,
                Err(e) => {
                    info!("[SYNC] 信标监听 socket 创建失败: {}", e);
                    return;
                }
            };
            if let Err(e) = sock.set_read_timeout(Some(std::time::Duration::from_millis(1000))) {
                info!("[SYNC] 信标 set_read_timeout 失败: {}", e);
                return;
            }
            let mut buf = [0u8; 512];
            loop {
                match sock.recv_from(&mut buf) {
                    Ok((len, src)) => {
                        let msg = String::from_utf8_lossy(&buf[..len]);
                        if !msg.starts_with(BEACON_MAGIC) {
                            continue;
                        }
                        let parts: Vec<&str> = msg.split('|').collect();
                        if parts.len() < 6 {
                            continue;
                        }
                        // 仅本机处于配对模式，且对端信标携带 pairing=1 时才记录发现
                        // （未点「开始配对」前设备列表保持为空）
                        if listen_pairing.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
                            continue;
                        }
                        if parts[5] != "1" {
                            continue;
                        }
                        let peer_id = parts[1].to_string();
                        if peer_id == listen_self_id {
                            continue;
                        }
                        let peer_name = parts[2].to_string();
                        let peer_type_str = parts[3].to_string();
                        let peer_port: u16 = parts[4].parse().unwrap_or(9877);
                        let peer_addr = src.ip().to_string();
                        let peer_type = match peer_type_str.as_str() {
                            "Windows" => DeviceType::Windows,
                            "Android" => DeviceType::Android,
                            _ => DeviceType::Other,
                        };
                        if let Ok(mut devs) = devices.lock() {
                            let is_new = !devs.contains_key(&peer_id);
                            devs.insert(
                                peer_id.clone(),
                                DeviceInfo {
                                    device_id: peer_id.clone(),
                                    device_name: peer_name.clone(),
                                    device_type: peer_type,
                                    addr: peer_addr.clone(),
                                    port: peer_port,
                                },
                            );
                            if is_new {
                                info!("[SYNC] 信标发现设备: {} @ {}:{}", peer_name, peer_addr, peer_port);
                            }
                        }
                    }
                    Err(_) => {}
                }
            }
        });

        info!("[SYNC] UDP 信标已启动 (port {})", BEACON_PORT);
        Ok(())
    }

    /// 设置配对口令并进入配对模式（设置页调用）。
    /// 随后 UI 调用 pair_with_all_discovered 完成与已发现设备的配对。
    pub fn enter_pairing(&self, code: &str) -> bool {
        self.set_pairing_code(code)
    }

    /// 与所有当前已发现的设备发起配对（需双方口令一致，蓝牙式确认）。
    /// 返回「已送达等待确认 / 立即完成」的设备数（Pending + Paired）。
    /// 一轮配对尝试结束后自动退出配对模式，避免界面一直停留在「配对中」。
    #[allow(dead_code)]
    pub async fn pair_with_all_discovered(&self) -> usize {
        let code = match self.pairing_code.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            Some(c) if !c.is_empty() => c,
            _ => return 0,
        };
        let peers = self.get_devices();
        let mut ok = 0usize;
        for dev in peers {
            if self.is_paired(&dev.device_id) {
                continue;
            }
            info!("[SYNC] 发起配对: {} @ {}:{}", dev.device_name, dev.addr, dev.port);
            let out = self.pair_to(&dev.addr, dev.port, &code).await;
            if out == PairOutcome::Pending || out == PairOutcome::Paired {
                ok += 1;
            }
        }
        // 一轮结束即退出配对模式（无论成功与否），避免 UI 状态卡死
        if self.in_pairing_mode() {
            self.set_pairing_code("");
            info!("[SYNC] 配对轮次结束，退出配对模式 (成功 {})", ok);
        }
        ok
    }

    /// 获取已发现的设备列表（mDNS + 信标，未配对）
    pub fn get_devices(&self) -> Vec<DeviceInfo> {
        let mut list: Vec<DeviceInfo> = self
            .devices
            .lock()
            .map(|d| d.values().cloned().collect())
            .unwrap_or_default();
        #[cfg(windows)]
        {
            let paired_addrs: Vec<String> = self
                .paired
                .lock()
                .map(|p| p.values().map(|x| x.addr.clone()).collect())
                .unwrap_or_default();
            for (name, addr) in crate::bt_rfcomm::bonded_devices() {
                if paired_addrs.iter().any(|a| a == &addr) {
                    continue;
                }
                if list.iter().any(|d| d.addr == addr) {
                    continue;
                }
                let id = format!(
                    "bt-{}",
                    addr.trim_start_matches("bt:").replace(':', "").to_ascii_lowercase()
                );
                list.push(DeviceInfo {
                    device_id: id,
                    device_name: name,
                    device_type: DeviceType::Other,
                    addr,
                    port: 0,
                });
            }
        }
        list
    }

    /// 处理收到的同步消息（由 HTTP server 调用）
    pub fn handle_sync_message(&self, msg: SyncMessage) -> Option<SyncMessage> {
        match msg {
            SyncMessage::Ping => Some(SyncMessage::Pong),
            SyncMessage::Pong => None,
            SyncMessage::ClipboardSync { text, timestamp, device_id } => {
                // 只接受已配对设备（或设备信息缺失时放行一次，兼容旧版）
                if !device_id.is_empty() && !self.is_paired(&device_id) {
                    info!("[SYNC] 忽略未配对设备的剪贴板: {}", device_id);
                    return None;
                }
                info!("[SYNC] 收到剪贴板同步: {} chars", text.len());
                if let Ok(mut rx) = self.clipboard_rx.lock() {
                    let newer = match rx.as_ref() {
                        Some((_, ts)) => timestamp >= *ts,
                        None => true,
                    };
                    if newer {
                        *rx = Some((text, timestamp));
                    }
                }
                None
            }
            SyncMessage::LexiconSync { entries, timestamp, device_id, is_master } => {
                // 主设备词库优先：发送方是主设备 → 直接覆盖本地；本机是主设备且发送方非主设备 → 忽略
                if self.is_master() && !is_master {
                    info!("[SYNC] 本机为主设备，忽略从设备词库");
                    return None;
                }
                info!("[SYNC] 收到词库同步: {} entries", entries.len());
                if let Ok(mut lex) = self.lexicon.lock() {
                    if is_master {
                        // 主设备词库为权威源：整体替换
                        lex.clear();
                    }
                    for entry in entries {
                        if let Some(existing) = lex.iter_mut().find(|e| e.word == entry.word && e.pinyin == entry.pinyin) {
                            if entry.last_modified > existing.last_modified {
                                *existing = entry;
                            }
                        } else {
                            lex.push(entry);
                        }
                    }
                }
                let _ = timestamp;
                let _ = device_id;
                None
            }
            SyncMessage::AiStatsSync { word_freq, bigram_freq, is_master, .. } => {
                if self.is_master() && !is_master {
                    info!("[SYNC] 本机为主设备，忽略从设备 AI 数据");
                    return None;
                }
                info!("[SYNC] 收到 AI 学习数据: {} words, {} bigrams", word_freq.len(), bigram_freq.len());
                if let Ok(mut rx) = self.ai_stats_rx.lock() {
                    *rx = Some((word_freq, bigram_freq));
                }
                None
            }
            SyncMessage::DeviceInfo { .. } => None,
        }
    }

    /// 构造剪贴板同步消息
    pub fn make_clipboard_sync(&self, text: &str) -> SyncMessage {
        SyncMessage::ClipboardSync {
            text: text.to_string(),
            timestamp: now_secs(),
            device_id: self.device_id.clone(),
        }
    }

    /// 构造 AI 学习数据同步消息
    pub fn make_ai_stats_sync(
        &self,
        word_freq: HashMap<String, u32>,
        bigram_freq: HashMap<String, HashMap<String, u32>>,
    ) -> SyncMessage {
        SyncMessage::AiStatsSync {
            word_freq,
            bigram_freq,
            device_id: self.device_id.clone(),
            is_master: self.is_master(),
        }
    }

    /// 广播剪贴板到所有已配对设备。
    /// 去重：内容哈希与上次广播一致则跳过（避免同一内容反复广播）。
    pub async fn broadcast_clipboard(&self, text: &str) {
        // 无已配对设备时不能记下去重哈希，否则配对后同样的内容不会再发
        if self.get_paired().is_empty() {
            return;
        }
        let hash = format!("{:x}", default_hash(text));
        {
            let mut last = self.last_clipboard_hash.lock().unwrap_or_else(|e| e.into_inner());
            if *last == hash {
                log::debug!("[SYNC] 剪贴板内容与上次一致，跳过广播 (hash={})", hash);
                return;
            }
            *last = hash.clone();
        }
        let msg = self.make_clipboard_sync(text);
        let body = match serde_json::to_string(&msg) {
            Ok(b) => b,
            Err(e) => {
                log::warn!("[SYNC] 序列化剪贴板同步消息失败: {}", e);
                return;
            }
        };
        log::info!(
            "[SYNC] 广播剪贴板文本: {} chars hash={} peers={}",
            text.len(),
            hash,
            self.get_paired().len()
        );
        self.post_to_paired("/sync/clipboard", body).await;
    }

    /// 广播图片/文件负载到所有已配对设备（JSON + base64）。
    pub async fn broadcast_payload(&self, kind: &str, name: &str, mime: &str, data: &[u8]) {
        let body = serde_json::json!({
            "type": "payload",
            "kind": kind,
            "name": name,
            "mime": mime,
            "data_b64": base64_encode(data),
            "timestamp": now_secs(),
            "device_id": self.device_id,
        });
        let body = match serde_json::to_string(&body) {
            Ok(b) => b,
            Err(e) => {
                log::warn!("[SYNC] 序列化负载消息失败: {}", e);
                return;
            }
        };
        self.post_to_paired("/sync/payload", body).await;
    }

    /// 广播 AI 学习数据到所有已配对设备。
    pub async fn broadcast_ai_stats(
        &self,
        word_freq: HashMap<String, u32>,
        bigram_freq: HashMap<String, HashMap<String, u32>>,
    ) {
        let msg = self.make_ai_stats_sync(word_freq, bigram_freq);
        let body = match serde_json::to_string(&msg) {
            Ok(b) => b,
            Err(e) => {
                log::warn!("[SYNC] 序列化 AI 统计同步消息失败: {}", e);
                return;
            }
        };
        self.post_to_paired("/sync/ai_stats", body).await;
    }

    /// 向所有已配对设备 POST 数据。
    async fn post_to_paired(&self, path: &str, body: String) {
        let peers = self.get_paired();
        if peers.is_empty() {
            return;
        }
        let client = match reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(12))
            .build()
        {
            Ok(c) => c,
            Err(e) => {
                log::warn!("[SYNC] 创建 HTTP client 失败: {}", e);
                return;
            }
        };
        for peer in peers {
            if peer.addr.is_empty() {
                continue;
            }
            let (host, real_port) = crate::bt_rfcomm::resolve_endpoint(&peer.addr, peer.port);
            if real_port == 0 {
                log::warn!("[SYNC] 跳过广播到 {}：蓝牙隧道未建立", peer.device_name);
                continue;
            }
            let url = format!("http://{}:{}{}", host, real_port, path);
            let peer_name = peer.device_name.clone();
            let req_body = body.clone();
            let c = client.clone();
            let bt_header = if crate::bt_rfcomm::is_bt_addr(&peer.addr) {
                crate::bt_rfcomm::local_mac()
            } else {
                None
            };
            tokio::spawn(async move {
                let mut rb = c
                    .post(&url)
                    .header("Content-Type", "application/json")
                    .body(req_body);
                if let Some(mac) = bt_header {
                    rb = rb.header(crate::bt_rfcomm::BT_ADDR_HEADER, mac);
                }
                if let Err(e) = rb.send().await {
                    log::warn!("[SYNC] 广播到 {} ({}) 失败: {}", peer_name, url, e);
                }
            });
        }
    }

    /// 同步词库（本地合并）
    pub fn sync_lexicon(&self, entries: &[LexiconEntry]) -> Result<(), String> {
        if let Ok(mut lex) = self.lexicon.lock() {
            for entry in entries {
                if let Some(existing) = lex.iter_mut().find(|e| e.word == entry.word && e.pinyin == entry.pinyin) {
                    if entry.last_modified > existing.last_modified {
                        *existing = entry.clone();
                    }
                } else {
                    lex.push(entry.clone());
                }
            }
        }
        Ok(())
    }

    /// 获取词库
    pub fn get_lexicon(&self) -> Vec<LexiconEntry> {
        self.lexicon.lock()
            .map(|l| l.clone())
            .unwrap_or_default()
    }

    /// 收到对端同步请求时刷新其 IP/端口（设备 DHCP 换地址后无需重新配对即可继续同步）。
    /// 仅更新已配对设备；返回是否发生变更。
    pub fn note_peer_endpoint(&self, device_id: &str, addr: &str, port: Option<u16>) -> bool {
        if device_id.is_empty() {
            return false;
        }
        let changed = {
            let mut paired = self.paired.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(p) = paired.get_mut(device_id) {
                let mut c = false;
                if !addr.is_empty() && p.addr != addr {
                    p.addr = addr.to_string();
                    c = true;
                }
                if let Some(pt) = port {
                    if pt != 0 && p.port != pt {
                        p.port = pt;
                        c = true;
                    }
                }
                c
            } else {
                false
            }
        };
        if changed {
            self.save_persist();
            info!("[SYNC] 更新已配对设备地址: {} -> {}:{:?}", device_id, addr, port);
        }
        changed
    }

    /// 最近一次词库同步时间（秒，0=从未同步）
    pub fn last_user_dict_sync_at(&self) -> u64 {
        self.last_user_dict_sync_at
            .lock()
            .map(|v| *v)
            .unwrap_or(0)
    }

    /// 收到对端词库/自学习快照（由 HTTP /sync/user_dict 端点调用）。
    /// 入队缓冲供各端轮询取出并合并进本地 UserDict（双向对等合并由 UserDict::merge_entries 完成）。
    /// 用队列 + 上限避免多台设备同时推送时后到覆盖先到。
    pub fn receive_user_dict(&self, entries: Vec<UserDictEntry>, hash: String) -> usize {
        let n = entries.len();
        info!("[SYNC] 收到词库快照: {} entries hash={}", n, hash);
        if let Ok(mut rx) = self.user_dict_rx.lock() {
            if rx.len() >= 16 {
                rx.pop_front();
            }
            rx.push_back((entries, hash));
        }
        if let Ok(mut at) = self.last_user_dict_sync_at.lock() {
            *at = now_secs();
        }
        n
    }

    /// 取出对端词库快照（每次取一次；返回 entries + 内容哈希）。
    pub fn take_user_dict(&self) -> Option<(Vec<UserDictEntry>, String)> {
        self.user_dict_rx.lock().ok().and_then(|mut rx| rx.pop_front())
    }

    /// 广播本地词库/自学习快照到所有已配对设备。
    /// 去重：内容哈希与上次广播一致则跳过（合并收敛后两端内容一致，不再重复广播）。
    pub async fn broadcast_user_dict(&self, entries: &[UserDictEntry]) {
        if entries.is_empty() || self.get_paired().is_empty() {
            return;
        }
        let hash = crate::decoder::user_dict::UserDict::user_dict_hash(entries);
        {
            let mut last = self.last_user_dict_hash.lock().unwrap_or_else(|e| e.into_inner());
            if *last == hash {
                log::debug!("[SYNC] 词库快照与上次一致，跳过广播 (hash={})", hash);
                return;
            }
            *last = hash.clone();
        }
        let req = UserDictSyncReq {
            entries: entries.to_vec(),
            device_id: self.device_id.clone(),
            timestamp: now_secs(),
            hash,
            port: self.http_port,
        };
        if let Ok(mut at) = self.last_user_dict_sync_at.lock() {
            *at = now_secs();
        }
        let body = match serde_json::to_string(&req) {
            Ok(b) => b,
            Err(e) => {
                log::warn!("[SYNC] 序列化词库同步消息失败: {}", e);
                return;
            }
        };
        log::info!(
            "[SYNC] 广播词库快照: {} entries peers={}",
            entries.len(),
            self.get_paired().len()
        );
        self.post_to_paired("/sync/user_dict", body).await;
    }

    /// 收到图片/文件负载（由 HTTP server 调用）
    pub fn receive_payload(&self, kind: &str, name: &str, mime: &str, data: Vec<u8>, device_id: &str) {
        info!("[SYNC] 收到负载: kind={} name={} size={}", kind, name, data.len());
        if let Ok(mut rx) = self.payload_rx.lock() {
            *rx = Some(PayloadItem {
                kind: kind.to_string(),
                name: name.to_string(),
                mime: mime.to_string(),
                data,
                timestamp: now_secs(),
                device_id: device_id.to_string(),
            });
        }
    }

    /// 取出收到的负载（每次取一次）
    pub fn take_payload(&self) -> Option<PayloadItem> {
        self.payload_rx.lock().ok().and_then(|mut rx| rx.take())
    }

    pub fn devices(&self) -> &Arc<Mutex<HashMap<String, DeviceInfo>>> {
        &self.devices
    }

    pub fn lexicon(&self) -> &Arc<Mutex<Vec<LexiconEntry>>> {
        &self.lexicon
    }
}

/// 自引用包装（供信标线程持有 SyncService 引用）
struct SelfRef<'a> {
    sync: &'a SyncService,
}

impl<'a> SelfRef<'a> {
    fn wrap(sync: &'a SyncService) -> Self {
        Self { sync }
    }
}

impl<'a> std::ops::Deref for SelfRef<'a> {
    type Target = SyncService;
    fn deref(&self) -> &Self::Target {
        self.sync
    }
}

/// 简易内容哈希（FNV-1a，用于剪贴板去重）
fn default_hash(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// 简易 base64 编码（避免引入额外依赖，仅用于小负载）
pub fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).map(|&v| v as u32).unwrap_or(0);
        let b2 = chunk.get(2).map(|&v| v as u32).unwrap_or(0);
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { TABLE[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[n as usize & 63] as char } else { '=' });
    }
    out
}

/// base64 解码
pub(crate) fn base64_decode(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let mut buf = 0u32;
    let mut bits = 0u32;
    for &c in s.as_bytes() {
        let v = match c {
            b'A'..=b'Z' => (c - b'A') as u32,
            b'a'..=b'z' => (c - b'a' + 26) as u32,
            b'0'..=b'9' => (c - b'0' + 52) as u32,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    out
}

/// 获取本机局域网 IP 地址（通过 UDP socket 探测路由）
fn get_local_ip() -> String {
    if let Ok(socket) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if socket.connect("8.8.8.8:80").is_ok() {
            if let Ok(local_addr) = socket.local_addr() {
                return local_addr.ip().to_string();
            }
        }
    }
    "127.0.0.1".to_string()
}
